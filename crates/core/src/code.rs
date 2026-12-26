//! Reading the words of a script without running it.
use crate::syscalls::SYSCALLS;
use std::collections::{BTreeMap, HashMap};

/// Operation numbers, as in the low half of an instruction word.
pub mod op {
    pub const JMP: u32 = 0x09;
    pub const JZ: u32 = 0x0a;
    pub const CALL: u32 = 0x0b;
    pub const END: u32 = 0x15;
    pub const NOP: u32 = 0x16;
    pub const SYS: u32 = 0x17;
    pub const RET: u32 = 0x18;
    pub const RESTART: u32 = 0x19;
    pub const POP: u32 = 0x1e;
    pub const PUSH: u32 = 0x1f;
    pub const ARGS: u32 = 0x20;
    pub const COUNT: u32 = 0x22;
}

/// Words behind each instruction.
fn operands(operation: u32) -> usize {
    match operation {
        0x01..=0x08 | op::JZ | 0x0c..=0x13 | op::SYS | 0x1a..=0x1c => 2,
        op::END | op::NOP | op::RET | op::RESTART => 0,
        _ => 1,
    }
}

/// Calls `visit` with the position, the operation and its operands; `None` marks words that are no code.
pub fn walk(code: &[u32], from: usize, to: usize, mut visit: impl FnMut(usize, Option<u32>, &[u32])) {
    let mut i = from.max(3);
    while i < to.min(code.len()) {
        let operation = code[i].wrapping_sub(0x1_0000);
        let args = if (1..op::COUNT).contains(&operation) {
            code.get(i + 1..i + 1 + operands(operation))
        } else {
            None
        };
        visit(i, args.map(|_| operation), args.unwrap_or(&[]));
        i += 1 + args.map_or(0, <[u32]>::len);
    }
}

/// For commands of newer games that the table lacks: how many arguments the script pushes for them,
/// taken from the most frequent number of pushes in front of each.
pub fn unlisted_arguments(code: &[u32]) -> HashMap<(u8, u8), usize> {
    let mut seen: HashMap<(u8, u8), BTreeMap<usize, u32>> = HashMap::new();
    let mut pushed = 0usize;
    walk(code, 0, usize::MAX, |_, operation, args| match operation {
        Some(op::PUSH) => pushed += 1,
        Some(op::POP) => pushed = pushed.saturating_sub(1),
        Some(op::SYS) => {
            let command = ((args[0] >> 16) as u8, args[0] as u8);
            *seen.entry(command).or_default().entry(pushed).or_default() += 1;
            pushed = 0
        }
        Some(op::JMP | op::JZ | op::CALL | op::END | op::RET | op::ARGS) | None => pushed = 0,
        Some(_) => {}
    });
    for &(category, function, ..) in SYSCALLS {
        seen.remove(&(category, function));
    }
    // The screen update is in no table either, and takes nothing.
    seen.retain(|&(category, _), _| category != 0xff);
    seen.into_iter()
        .filter_map(|(command, counts)| {
            let (pushes, _) = counts.into_iter().max_by_key(|&(_, times)| times)?;
            Some((command, pushes))
        })
        .collect()
}

//! Memory model and instruction decoding of the Sv20 virtual machine.
use crate::tables::Tables;

const STACK: usize = 0; // 64 words, operand type 3
const LOCAL: usize = 64; // 255 words, type 4
const GLOBAL: usize = 0x13f; // type 1, 1024 words
const ARRAY: usize = 0x53f; // type 5, 4096 words
const WORK: usize = 0x153f; // type 2, 512 words
const BASE: usize = 0x173f; // type 9
const ARG_TOP: usize = 0x1740;
const ARGS: usize = 0x1741; // type 8, 512 words
const SIZE: usize = ARGS + 512;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameKind {
    Call,
    Button,
    Thread,
}

#[derive(Clone, Debug)]
pub struct Frame<B> {
    pub pc: usize,
    pub kind: FrameKind,
    pub block: B,
}

#[derive(Clone)]
pub struct Vm<B> {
    mem: Vec<i32>,
    pub table: Vec<i32>,
    pub sp: usize,
    /// Word index of the next instruction.
    pub pc: usize,
    pub ret: usize,
    pub frames: Vec<Frame<B>>,
    pub saved: Vec<Vec<i32>>,
}

enum Loc {
    Mem(usize),
    Table(usize),
    Imm(i32),
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Next,
    Syscall(u8, u8),
    Returned(FrameKind),
    Reset,
    Restart,
    End,
    Fault(String),
}

impl<B: Default> Vm<B> {
    pub fn new(tables: &Tables) -> Self {
        Self {
            mem: vec![0; SIZE],
            table: tables.mem.clone(),
            sp: 0,
            pc: tables.entry() as usize / 4,
            ret: 0,
            frames: vec![],
            saved: vec![],
        }
    }
    fn idx(base: usize, len: usize, i: i32) -> Option<usize> {
        usize::try_from(i).ok().filter(|&i| i < len).map(|i| base + i)
    }
    /// Scripts do index slightly outside a region; the regions are contiguous (same layout as the
    /// original runtime), so only leaving the whole block is an error.
    fn mem_idx(base: usize, i: i32) -> Option<usize> {
        usize::try_from(base as i64 + i as i64).ok().filter(|&i| i < SIZE)
    }
    fn operand(&mut self, code: &[u32]) -> Option<Loc> {
        let word = *code.get(self.pc)?;
        self.pc += 1;
        let low = (word & 0xffff) as usize;
        let high = (word >> 16 & 0xfff) as i32;
        let loc = |s: &Self| s.mem.get(LOCAL + low).copied().filter(|_| low < 255);
        Some(match word >> 28 {
            1 => Loc::Mem(Self::mem_idx(GLOBAL, loc(self)?)?),
            2 => Loc::Mem(Self::mem_idx(WORK, loc(self)?)?),
            3 => Loc::Mem(Self::idx(STACK, 64, low as i32)?),
            4 => Loc::Mem(Self::idx(LOCAL, 255, low as i32)?),
            5 => {
                let h = if high != 0 { high + self.mem[BASE] } else { 0 };
                Loc::Mem(Self::mem_idx(ARRAY, h.checked_add(loc(self)?)?)?)
            }
            6 => Loc::Table(Self::idx(4, self.table.len(), high.checked_add(loc(self)?)?)?),
            7 => {
                let h = *self.table.get(high as usize + 4)? >> 16 & 0xfff;
                Loc::Table(Self::idx(4, self.table.len(), h.checked_add(loc(self)?)?)?)
            }
            8 => Loc::Mem(Self::mem_idx(ARGS, self.mem[ARG_TOP].checked_sub(low as i32)?)?),
            9 => Loc::Mem(BASE),
            _ => Loc::Imm(word as i32),
        })
    }
    fn read(&self, l: &Loc) -> Option<i32> {
        match *l {
            Loc::Mem(i) => self.mem.get(i).copied(),
            Loc::Table(i) => self.table.get(i).copied(),
            Loc::Imm(v) => Some(v),
        }
    }
    fn write(&mut self, l: &Loc, v: i32) -> Option<()> {
        match *l {
            Loc::Mem(i) => *self.mem.get_mut(i)? = v,
            Loc::Table(i) => *self.table.get_mut(i)? = v,
            Loc::Imm(_) => {}
        }
        Some(())
    }
    pub fn push(&mut self, v: i32) {
        if self.sp < 64 {
            self.mem[STACK + self.sp] = v;
            self.sp += 1;
        }
    }
    pub fn pop(&mut self) -> i32 {
        self.sp = self.sp.saturating_sub(1);
        self.mem[STACK + self.sp]
    }
    pub fn set_ret(&mut self, v: i32) {
        if self.ret < 255 {
            self.mem[LOCAL + self.ret] = v
        }
    }
    pub fn array_get(&self, i: i32) -> i32 {
        Self::idx(ARRAY, 4096, i).map_or(0, |i| self.mem[i])
    }
    pub fn array_set(&mut self, i: i32, v: i32) {
        if let Some(i) = Self::idx(ARRAY, 4096, i) {
            self.mem[i] = v
        }
    }
    pub fn global(&self, i: i32) -> i32 {
        Self::idx(GLOBAL, 1024, i).map_or(0, |i| self.mem[i])
    }
    pub fn work(&self, i: i32) -> i32 {
        Self::idx(WORK, 512, i).map_or(0, |i| self.mem[i])
    }
    pub fn base(&self) -> i32 {
        self.mem[BASE]
    }
    pub fn arg_top(&self) -> i32 {
        self.mem[ARG_TOP]
    }
    pub fn globals(&self) -> &[i32] {
        &self.mem[GLOBAL..GLOBAL + 1024]
    }
    pub fn globals_mut(&mut self) -> &mut [i32] {
        &mut self.mem[GLOBAL..GLOBAL + 1024]
    }
    pub fn work_mem(&self) -> &[i32] {
        &self.mem[WORK..WORK + 512]
    }
    pub fn work_mem_mut(&mut self) -> &mut [i32] {
        &mut self.mem[WORK..WORK + 512]
    }
    pub fn stack(&self) -> &[i32] {
        &self.mem[STACK..STACK + 64]
    }
    pub fn args(&self) -> &[i32] {
        &self.mem[ARGS..ARGS + 512]
    }
    /// Overwrites the regions a save file contains; the others keep their values.
    pub fn restore(&mut self, globals: &[i32], stack: &[i32], args: &[i32], base: i32, arg_top: i32) {
        self.mem[GLOBAL..GLOBAL + 1024].copy_from_slice(globals);
        self.mem[STACK..STACK + 64].copy_from_slice(stack);
        self.mem[ARGS..ARGS + 512].copy_from_slice(args);
        (self.mem[BASE], self.mem[ARG_TOP]) = (base, arg_top);
    }
    /// Forgets calls and all values except arrays, work memory and tables.
    pub fn clear(&mut self) {
        self.mem[..ARRAY].fill(0);
        self.mem[BASE..].fill(0);
        self.sp = 0;
        self.frames.clear();
        self.saved.clear();
    }
    pub fn clear_globals(&mut self) {
        self.mem[GLOBAL..GLOBAL + 1024].fill(0)
    }
    pub fn save_array(&mut self) {
        if self.saved.len() < 32 {
            self.saved.push(self.mem[ARRAY..WORK].to_vec())
        }
    }
    pub fn restore_array(&mut self) {
        if let Some(v) = self.saved.pop() {
            self.mem[ARRAY..WORK].copy_from_slice(&v)
        }
    }
    pub fn call(&mut self, target: usize, kind: FrameKind, block: B) {
        self.frames.push(Frame {
            pc: self.pc,
            kind,
            block,
        });
        self.pc = target;
    }

    pub fn step(&mut self, tables: &Tables) -> Step {
        let at = self.pc;
        self.exec(tables).unwrap_or_else(|| {
            Step::Fault(format!(
                "bad operand or memory access at word {at}, code {:#x}",
                tables.code.get(at).copied().unwrap_or(0)
            ))
        })
    }

    fn exec(&mut self, tables: &Tables) -> Option<Step> {
        let code = &tables.code[..];
        let op = *code.get(self.pc)?;
        self.pc += 1;
        if op >> 16 != 1 {
            return Some(Step::Fault(format!(
                "invalid opcode {op:#x} at word {}",
                self.pc - 1
            )));
        }
        let label = |id: i32| tables.label(id).map(|b| b as usize / 4);
        match op & 0xffff {
            o @ (0x01..=0x08 | 0x0c..=0x13 | 0x1a..=0x1c) => {
                let location = self.operand(code)?;
                let s = self.operand(code)?;
                let right = self.read(&s)?;
                let left = if o == 1 { 0 } else { self.read(&location)? };
                let result = match o {
                    0x01 => right,
                    0x02 => left.wrapping_add(right),
                    0x03 => left.wrapping_sub(right),
                    0x04 => left.wrapping_mul(right),
                    0x05 => {
                        if right == 0 {
                            left
                        } else {
                            left.wrapping_div(right)
                        }
                    }
                    0x06 => left & right,
                    0x07 => left | right,
                    0x08 => left ^ right,
                    0x0c => (left == right) as i32,
                    0x0d => (left != right) as i32,
                    0x0e => (left <= right) as i32,
                    0x0f => (left >= right) as i32,
                    0x10 => (left < right) as i32,
                    0x11 => (left > right) as i32,
                    0x12 => (left != 0 || right != 0) as i32,
                    0x13 => (left != 0 && right != 0) as i32,
                    0x1a => {
                        if right == 0 {
                            0
                        } else {
                            left.wrapping_rem(right)
                        }
                    }
                    0x1b => left.wrapping_shl(right as u32),
                    _ => left.wrapping_shr(right as u32),
                };
                self.write(&location, result)?;
            }
            0x09 => {
                let l = self.operand(code)?;
                self.pc = label(self.read(&l)?)?;
            }
            0x0a => {
                let id = *code.get(self.pc)? as i32;
                self.pc += 1;
                let c = self.operand(code)?;
                if self.read(&c)? == 0 {
                    self.pc = label(id)?
                }
            }
            0x0b => {
                let l = self.operand(code)?;
                let to = label(self.read(&l)?)?;
                if self.frames.len() > 4096 {
                    return Some(Step::Fault("call stack overflow".into()));
                }
                self.call(to, FrameKind::Call, B::default());
            }
            o @ (0x14 | 0x1d) => {
                let i = (*code.get(self.pc)? & 0xffff) as i32;
                self.pc += 1;
                let i = Self::idx(LOCAL, 255, i)?;
                self.mem[i] = if o == 0x14 {
                    (self.mem[i] == 0) as i32
                } else {
                    self.mem[i].wrapping_neg()
                };
            }
            0x15 => return Some(Step::End),
            0x16 => {}
            0x17 => {
                let (f, r) = (*code.get(self.pc)?, *code.get(self.pc + 1)?);
                self.pc += 2;
                self.ret = r as usize;
                return Some(Step::Syscall((f >> 16) as u8, f as u8));
            }
            0x18 => {
                let Some(f) = self.frames.last() else {
                    return Some(Step::Restart);
                };
                self.pc = f.pc;
                return Some(Step::Returned(f.kind)); // engine pops the frame to recover its block
            }
            0x19 => return Some(Step::Reset),
            0x1e => {
                let d = self.operand(code)?;
                let v = self.pop();
                self.write(&d, v)?;
            }
            0x1f => {
                let s = self.operand(code)?;
                let v = self.read(&s)?;
                self.push(v);
            }
            0x20 => {
                let n = self.operand(code)?;
                for _ in 0..self.read(&n)?.max(0) {
                    let v = self.pop();
                    let top = self.mem[ARG_TOP];
                    let i = Self::idx(ARGS, 512, top)?;
                    self.mem[i] = v;
                    self.mem[ARG_TOP] = top + 1;
                }
                self.push(self.mem[ARG_TOP]);
            }
            0x21 => {
                let n = self.operand(code)?;
                self.mem[ARG_TOP] = self.mem[ARG_TOP].wrapping_sub(self.read(&n)?);
                self.pop();
            }
            _ => return Some(Step::Fault(format!("unknown opcode {op:#x}"))),
        }
        Some(Step::Next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(body: &[u32]) -> Vm<()> {
        let mut code = vec![0, 0, 12];
        code.extend_from_slice(body);
        code.push(0x10015);
        let t = Tables {
            code,
            text: vec![],
            files: vec![],
            mem: vec![0; 16],
            points: vec![0; 5],
        };
        let mut vm = Vm::new(&t);
        loop {
            match vm.step(&t) {
                Step::Next => {}
                Step::End => return vm,
                s => panic!("{s:?}"),
            }
        }
    }
    const L0: u32 = 0x4000_0000;
    #[test]
    fn arithmetic_and_indirect() {
        // l0 = 5; g[l0] = 7; l1 = g[l0]; l1 *= -3
        let vm = run(&[
            0x10001,
            L0,
            5,
            0x10001,
            0x1000_0000,
            7,
            0x10001,
            L0 + 1,
            0x1000_0000,
            0x10001,
            L0 + 2,
            3,
            0x1001d,
            L0 + 2,
            0x10004,
            L0 + 1,
            L0 + 2,
        ]);
        assert_eq!((vm.mem[LOCAL], vm.mem[LOCAL + 1], vm.global(5)), (5, -21, 7));
    }
    #[test]
    fn far_index_faults() {
        let t = Tables {
            code: vec![0, 0, 12, 0x10001, L0, 0x8000, 0x10001, 0x1000_0000, 1],
            text: vec![],
            files: vec![],
            mem: vec![],
            points: vec![],
        };
        let mut vm: Vm<()> = Vm::new(&t);
        assert_eq!(vm.step(&t), Step::Next);
        assert!(matches!(vm.step(&t), Step::Fault(_)));
    }
    #[test]
    fn stack_args() {
        // push 1, push 2, move both to args, l0 = arg1 (type 8), drop
        let vm = run(&[
            0x1001f,
            1,
            0x1001f,
            2,
            0x10020,
            2,
            0x10001,
            L0,
            0x8000_0001,
            0x10001,
            L0 + 1,
            0x8000_0002,
            0x10021,
            2,
        ]);
        assert_eq!(
            (vm.mem[LOCAL], vm.mem[LOCAL + 1], vm.sp, vm.mem[ARG_TOP]),
            (1, 2, 0, 0)
        );
    }
}

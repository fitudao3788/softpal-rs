//! Commands of the buttons.
use super::*;

impl Engine {
    pub(super) fn button_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // btn_init
            0 => {
                let [g, over, click] = self.args();
                // A group in use stays as it is.
                if let Some(g) = self.state.groups.get_mut(g as usize).filter(|g| !g.active) {
                    *g = Group {
                        active: true,
                        sounds: [over, click],
                        pushed: -1,
                        onmouse: -1,
                        offmouse: -1,
                        ..Default::default()
                    }
                }
            }
            1 => {
                let [g] = self.args();
                self.release_group(g, true)
            }
            // btn_set
            3 => {
                let [g, i, file, click, over, leave, flags] = self.args();
                if !(0..16).contains(&g) || !(0..128).contains(&i) {
                    return;
                }
                let z = BUTTON_Z + self.state.priority - i;
                if self.put(BTN_SLOT + g * 128 + i, file, z).is_some() {
                    self.state.groups[g as usize].buttons.insert(
                        i,
                        Button {
                            click,
                            over,
                            leave,
                            enabled: true,
                            toggle: 0,
                            flags,
                            look: 0,
                        },
                    );
                    // Buttons of the text window appear together with it.
                    if self.state.text.btn_group == Some(g) {
                        self.state.queue.retain(|q| q.0 != BTN_SLOT + g * 128 + i)
                    }
                }
            }
            // btn_hide, btn_show
            4 | 5 => {
                let [g, i] = self.args();
                let v: Vec<i32> = if i == -1 { self.group_ids(g) } else { vec![i] };
                self.state
                    .queue
                    .extend(v.into_iter().map(|i| (BTN_SLOT + g * 128 + i, function == 5)));
            }
            // btn_set_pos
            6 => {
                let [g, i, x, y] = self.args();
                if let Some(s) = self.button(g, i) {
                    (s.x, s.y) = (x, y)
                }
            }
            // btn_set_rect
            7 => {
                let [g, i, x, y, w, h] = self.args();
                if let Some(s) = self.button(g, i) {
                    s.rect = Some([x, y, x + w, y + h])
                }
            }
            // btn_release
            8 => {
                let [g, i] = self.args();
                let over = self.state.groups.get(g as usize).and_then(|g| g.entered);
                if over.is_some_and(|o| i == -1 || i == o) {
                    self.leave_button(g)
                }
                if i == -1 {
                    self.release_group(g, false)
                } else {
                    self.release_button(g, i)
                }
            }
            9 => {
                let [g, i, range, vertical, snap] = self.args();
                let mouse = self.input.mouse;
                let slot = BTN_SLOT + g * 128 + i;
                let Some((w, h)) = self.state.sprites.get(&slot).and_then(|s| self.cell_size(s)) else {
                    return;
                };
                let sprite = self.state.sprites.get_mut(&slot).unwrap();
                // Outside of the window it stays where it is.
                if (if vertical == 0 { mouse.0 } else { mouse.1 }) == -1 {
                    let value = if vertical == 0 { sprite.ox } else { sprite.oy };
                    return self.ret(value);
                }
                let v = if vertical == 0 {
                    mouse.0 - w / 2 - sprite.x
                } else {
                    mouse.1 - h / 2 - sprite.y
                }
                .clamp(0, range.max(0));
                let r = range.max(100);
                if vertical == 0 {
                    sprite.ox = v
                } else {
                    sprite.oy = v + if snap != 0 && v != r { v % (r / 100) } else { 0 }
                }
                self.ret(v)
            }
            0xa => {
                let [g, i, a, vertical, b] = self.args();
                if let Some(s) = self.button(g, i) {
                    let v = a * b / 100;
                    if vertical == 0 { s.ox = v } else { s.oy = v }
                }
            }
            0xb => {
                let [g, _] = self.args();
                let up = self.ext.on & keys::LEFT_BUTTON == 0;
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    g.released = up
                }
            }
            0xc => {
                let [g, _] = self.args();
                let up = self.ext.pull & keys::LEFT_BUTTON != 0;
                let end = self.state.groups.get_mut(g as usize).is_none_or(|g| {
                    g.released |= up;
                    g.released
                });
                // Waits for the next frame only while it goes on.
                self.yielded = !end;
                self.ret(if end { -1 } else { 0 })
            }
            // btn_set_toggle
            0xd => {
                let [g, i, v] = self.args();
                if let Some(button) = self
                    .state
                    .groups
                    .get_mut(g as usize)
                    .and_then(|g| g.buttons.get_mut(&i))
                {
                    (button.toggle, button.look) = (v, 0)
                }
                if let Some(s) = self.button(g, i) {
                    s.cell.1 = v * 3
                }
            }
            0xe => {
                let [g, i, x, y] = self.args();
                let Some((a, b)) = self.button(g, i).map(|s| (s.x + s.ox, s.y + s.oy)) else {
                    return;
                };
                self.state.vm.array_set(x, a);
                self.state.vm.array_set(y, b);
            }
            // btn_enable
            0xf => {
                let [g, i, on] = self.args();
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    for (k, b) in g.buttons.iter_mut() {
                        if i == -1 || *k == i {
                            b.enabled = on != 0
                        }
                    }
                }
            }
            // btn_set_alpha
            0x10 => {
                let [g, i, a] = self.args();
                if let Some(s) = self.button(g, i) {
                    s.color = s.color & 0xff_ffff | (a.clamp(0, 255) as u32) << 24
                }
            }
            // btn_get_push, btn_get_onmouse, btn_get_offmouse
            0x11 | 0x17 | 0x19 => {
                let [g] = self.args();
                let v = self.state.groups.get(g as usize).map_or(-1, |g| match function {
                    0x11 => g.pushed,
                    0x17 => g.onmouse,
                    _ => g.offmouse,
                });
                self.ret(v)
            }
            0x12 => {
                let [g, i, kind] = self.args();
                if let Some(l) = self.state.linked.get_mut((kind - 1) as usize) {
                    *l = usize::try_from(g).ok().map(|g| (g, i))
                }
                // The area that opens the hidden part of the window lies behind it.
                if kind == 4
                    && let Some(s) = self.button(g, i)
                {
                    s.z = TEXT_Z
                }
            }
            // btn_lock
            0x13 => {
                let [g, t] = self.args();
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    g.lock_until = Some(if t > 0 { now + t as u64 } else { u64::MAX })
                }
            }
            // btn_unlock
            0x14 => {
                let [g] = self.args();
                if let Some(g) = self.state.groups.get_mut(g as usize) {
                    g.lock_until = None
                }
            }
            // btn_set_anim
            0x15 => {
                let [g, i, file, defer] = self.args();
                self.set_anim(BTN_SLOT + g * 128 + i, file, defer != 0)
            }
            // btn_set_hit
            0x16 => {
                let [g, i] = self.args();
                if let Some(group) = self
                    .state
                    .groups
                    .get_mut(g as usize)
                    .filter(|g| g.down.is_none() && g.buttons.contains_key(&i))
                {
                    group.down = Some((i, None))
                }
            }
            // btn_onmouse_clear
            0x1a => {
                let [g] = self.args();
                self.leave_button(g)
            }
            // btn_anim_clear
            0x18 => {
                let [g, i] = self.args();
                if let Some(s) = self.button(g, i) {
                    s.anim = None;
                    s.anim_off = Offset::default()
                }
            }
            _ => self.unknown_command(8, function),
        }
    }
}

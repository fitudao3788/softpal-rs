//! Commands of music, effects and voices.
use super::*;

impl Engine {
    pub(super) fn music_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            // bgm_play
            0 => {
                let [ch, file, flags, fade, a, b, c] = self.args();
                self.mark(file);
                let voice_name = self.name(file);
                self.stop(Bus::Bgm, ch, fade);
                let fade = self.fade(Bus::Bgm, flags, fade);
                self.play(
                    Bus::Bgm,
                    ch.max(0),
                    &voice_name,
                    Playing {
                        file,
                        flags,
                        args: [a, b, c],
                        ..Default::default()
                    },
                    fade,
                );
            }
            // bgm_stop
            1 => {
                let [ch, fade] = self.args();
                self.stop(Bus::Bgm, ch, fade)
            }
            // bgm_set_volume
            2 => self.set_volume(BGM),
            // bgm_get_volume
            3 => self.get_volume(BGM),
            // bgm_pause
            7 => {
                let [ch, p, fade] = self.args();
                self.pause(Bus::Bgm, ch.max(0), p != 0, fade)
            }
            // get_bgm_filename
            8 => {
                let [dst] = self.args();
                let name = self
                    .state
                    .sounds
                    .iter()
                    .find(|(k, _)| k.0 == Bus::Bgm)
                    .map(|(_, p)| p.name.trim_end_matches(".OGG").to_string());
                self.set_string(dst, name.clone().unwrap_or_default().into_bytes());
                self.ret(name.is_some() as i32)
            }
            // set_master_volume
            0xb => self.set_volume(MASTER),
            // get_master_volume
            0xc => self.get_volume(MASTER),
            // bgm_set_auto_volume
            6 => {
                let [on, v] = self.args();
                (self.system.duck[0], self.system.duck[1]) = (on, v);
                self.push_volumes()
            }
            // mute_master_volume, bgm_mute
            0xd | 0xe => {
                let [muted] = self.args();
                self.system.audible[if function == 0xd { MASTER } else { BGM }] = (muted == 0) as i32;
                self.push_volumes()
            }
            // mute_bgm_auto_volume
            0xf => {
                let [m] = self.args();
                self.system.duck[2] = (m == 0) as i32;
                self.push_volumes()
            }
            // bgm_get_auto_volume
            4 => {
                let v = self.system.duck[1];
                self.ret(v)
            }
            5 => {
                let [ch, v, fade] = self.args();
                let fade = if self.skipping() { 0 } else { fade.max(0) as u32 };
                if let Some(p) = self.state.sounds.get(&(Bus::Bgm, ch)) {
                    self.state.fades.insert((Bus::Bgm, ch), (p.volume, v, now, fade));
                }
            }
            // bgm_load
            9 => {
                let [ch, file, a, b, c] = self.args();
                self.mark(file);
                let n = self.name(file);
                self.state.loaded_bgm.insert(ch, (file, n, [a, b, c]));
            }
            // bgm_play2
            0xa => {
                let [ch, flags, fade] = self.args();
                let Some((file, n, args)) = self.state.loaded_bgm.get(&ch).cloned() else {
                    return;
                };
                let flags = if args != [0; 3] { flags | 16 } else { flags & !16 };
                let ms = if flags & 4 == 0 {
                    0
                } else if self.skipping() {
                    fade >> 4
                } else {
                    fade
                };
                self.stop(Bus::Bgm, ch, 0);
                self.play(
                    Bus::Bgm,
                    ch,
                    &n,
                    Playing {
                        file,
                        flags,
                        args,
                        ..Default::default()
                    },
                    ms,
                );
            }
            _ => self.unknown_command(4, function),
        }
    }

    pub(super) fn sound_effect_command(&mut self, function: u8) {
        match function {
            // se_mute
            0xe => {
                let [m, k] = self.args();
                self.system.audible[SE + k.clamp(0, 2) as usize] = (m == 0) as i32;
                self.push_volumes()
            }
            // se_load
            0 => {
                let [file, ch, kind] = self.args();
                let voice_name = self.name(file);
                self.state.loaded.insert(ch, (file, voice_name, kind));
            }
            // se_play
            1 => {
                let [ch, flags, fade] = self.args();
                if let Some((file, n, kind)) = self.state.loaded.get(&ch).cloned() {
                    self.effect(ch, file, &n, flags, fade, kind)
                }
            }
            // se_unload
            6 => {
                let [ch] = self.args();
                self.state.loaded.remove(&ch);
            }
            // se_play_ex
            2 => {
                let [ch, file, flags, fade, kind] = self.args();
                self.mark(file);
                let name = self.name(file);
                // A given channel falls silent even if the new effect is skipped.
                let ch = if ch == -1 {
                    self.free_channel(Bus::Se, 16)
                } else {
                    self.stop(Bus::Se, ch, 0);
                    ch
                };
                self.effect(ch, file, &name, flags, fade, kind);
                self.ret(ch)
            }
            // se_stop
            3 => {
                let [ch, fade] = self.args();
                self.stop(Bus::Se, ch, fade)
            }
            // se_set_volume
            4 => {
                let [v, k] = self.args();
                self.system.volumes[SE + k.clamp(0, 2) as usize] = v.clamp(0, 100) * 100;
                self.push_volumes()
            }
            // se_get_volume
            5 => {
                let [k] = self.args();
                self.get_volume(SE + k.clamp(0, 2) as usize)
            }
            // se_set_pan
            0xd => {
                let [x] = self.args();
                self.state.se_pan = pan_at(
                    match x {
                        ..0 => -column(1),
                        0..=20 => column(x),
                        _ => width() as i32 + column(1),
                    },
                    self.system.pan_range,
                )
            }
            // se_wait
            7 => {
                let [ch] = self.args();
                self.state.block = Block::Sound(Bus::Se, ch)
            }
            // set_se_info
            8 => {
                let [i, file, volume, on] = self.args();
                if file == NONE {
                    self.ext.effects.remove(&i);
                } else {
                    let n = self.name(file);
                    self.ext.effects.insert(i, (on != 0, volume, n));
                }
            }
            // get_se_ex_volume
            9 => {
                let [i] = self.args();
                let v = self.ext.effects.get(&i).map_or(0, |e| e.1);
                self.ret(v)
            }
            // set_se_ex_volume
            0xa => {
                let [i, v] = self.args();
                if let Some(e) = self.ext.effects.get_mut(&i) {
                    e.1 = v.clamp(0, 100)
                }
            }
            // se_enable
            0xb => {
                let [i, on] = self.args();
                if let Some(e) = self.ext.effects.get_mut(&i) {
                    e.0 = on != 0
                }
            }
            // is_se_enable
            0xc => {
                let [i] = self.args();
                let v = self.ext.effects.get(&i).map_or(-1, |e| e.0 as i32);
                self.ret(v)
            }
            _ => self.unknown_command(5, function),
        }
    }

    pub(super) fn voice_command(&mut self, function: u8) {
        match function {
            // bgv_mute, voice_mute
            0x14 | 0x18 => {
                let [muted] = self.args();
                self.system.audible[if function == 0x18 { VOICE } else { BGV }] = (muted == 0) as i32;
                self.push_volumes()
            }
            // set_voice_info
            4 => {
                let [i, prefix, vol, on] = self.args();
                self.mark(prefix);
                let mut name = [0; 16];
                crate::save::put_str(&mut name, &upper(self.name_bytes(prefix)));
                if let Some(v) = self.speaker_slot(i) {
                    *v = (1, on, vol, name)
                }
            }
            // voice_call
            0 | 0x19 => {
                let [ch, file, flags, fade] = self.args();
                let ch = if ch == -1 {
                    self.free_channel(Bus::Voice, 8)
                } else {
                    ch
                };
                let ok = self.voice(ch, file, flags, fade);
                if ok && flags & 2 != 0 {
                    self.state.block = Block::Sound(Bus::Voice, ch)
                }
                self.ret(ch)
            }
            // voice_stop
            1 => {
                let [ch, fade] = self.args();
                self.stop(Bus::Voice, ch, fade)
            }
            // voice_set_volume
            2 => self.set_volume(VOICE),
            // voice_get_volume
            3 => self.get_volume(VOICE),
            // voice_enable
            5 => {
                let [i, on, _] = self.args();
                if let Some(v) = self.speaker_slot(i) {
                    v.1 = on
                }
            }
            // is_voice_enable
            6 => {
                let [i] = self.args();
                let v = self.speaker_slot(i).map_or(1, |v| v.1);
                self.ret(v)
            }
            // bgv_play
            8 => {
                let [ch, file, flags, fade] = self.args();
                self.mark(file);
                let voice_name = self.name(file);
                let ch = if ch == -1 {
                    self.free_channel(Bus::Bgv, 8)
                } else {
                    ch
                };
                self.stop(Bus::Bgv, ch, 0);
                if self.state.bgv_off.contains(&ch) || self.state.bgv_off.contains(&-1) {
                    return self.ret(ch);
                }
                let fade = self.fade(Bus::Bgv, flags, fade);
                self.play(
                    Bus::Bgv,
                    ch,
                    &voice_name,
                    Playing {
                        file,
                        flags,
                        ..Default::default()
                    },
                    fade,
                );
                self.ret(ch)
            }
            // bgv_stop
            9 => {
                let [ch, fade] = self.args();
                self.stop(Bus::Bgv, ch, fade);
                self.state.bgv_auto.retain(|k, _| ch != -1 && *k != ch);
                self.state.bgv_held.retain(|k| ch != -1 && *k != ch);
            }
            // get_voice_ex_volume
            0xb => {
                let [i] = self.args();
                let v = self.speaker_slot(i).map_or(100, |v| v.2);
                self.ret(v)
            }
            // set_voice_ex_volume
            0xc => {
                let [i, v, _] = self.args();
                if let Some(e) = self.speaker_slot(i) {
                    e.2 = v.clamp(0, 100)
                }
            }
            7 => {
                let [v] = self.args();
                self.system.voice_keep = v
            }
            // voice_autopan_initialize
            0xe => {
                let [v] = self.args();
                self.system.pan_range = v.clamp(0, 100) * 100
            }
            // voice_autopan_enable
            0xf => {
                let [v] = self.args();
                self.system.autopan = v
            }
            // set_voice_autopan
            0x10 => {
                let [slot, i, name, column] = self.args();
                let name = if i == -1 && column == 0 {
                    String::new()
                } else {
                    self.name(name)
                };
                if let Some(p) = self.state.pan.get_mut(slot as usize) {
                    *p = if name.is_empty() {
                        (0, false, name)
                    } else {
                        (i, column != 0, name)
                    }
                }
            }
            // is_voice_autopan_enable
            0x11 => {
                let v = self.system.autopan;
                self.ret(v)
            }
            // bgv_pause
            0x13 => {
                let [ch, on, fade] = self.args();
                self.pause(Bus::Bgv, ch, on != 0, fade)
            }
            // set_bgv_auto_volume
            0x17 => {
                let [ch, name] = self.args();
                let n = self.name(name);
                self.state.bgv_auto.insert(ch, n);
            }
            // voice_wait
            0x12 => {
                let [ch] = self.args();
                self.state.block = Block::Sound(Bus::Voice, ch)
            }
            // set_bgv_volume
            0x15 => self.set_volume(BGV),
            // get_bgv_volume
            0x16 => self.get_volume(BGV),
            // bgv_enable
            0xa => {
                let [ch, on] = self.args();
                self.state.bgv_off.retain(|c| ch != -1 && *c != ch);
                if on == 0 {
                    self.state.bgv_off.push(ch);
                    self.stop(Bus::Bgv, ch, 0)
                }
            }
            // voice_check_enable
            0xd => {
                let _ = self.args::<1>();
            }
            // voice_call_clear
            0x1a => {
                let [ch] = self.args();
                self.stop(Bus::Voice, ch, 0)
            }
            _ => self.unknown_command(0xd, function),
        }
    }
}

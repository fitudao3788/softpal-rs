//! Commands of the movies.
use super::*;

impl Engine {
    pub(super) fn movie_command(&mut self, function: u8) {
        let now = self.state.now;
        match function {
            0 => {
                let [file, _] = self.args();
                let n = self.name(file);
                if !self.fast() && self.open_movie(-1, &n, false) {
                    self.state.block = Block::Movie
                }
            }
            // msp_set
            1 => {
                let [file, i, x, y, z, looped, _, _] = self.args();
                if !(0..128).contains(&i) {
                    return;
                }
                self.remove(i);
                let n = self.name(file);
                if self.open_movie(i, &n, looped != 0) {
                    let mut s = Sprite::new(Source::Movie(i), file, SPRITE_Z + self.state.priority - i);
                    (s.name, s.looped) = (n, looped != 0);
                    (s.x, s.y, s.depth) = (x, y, z);
                    self.state.sprites.insert(i, s);
                    self.state.queue.push((i, true));
                }
            }
            // msp_wait
            3 => {
                let [i] = self.args();
                if self.movies.contains_key(&i) {
                    self.state.block = Block::Sprite(i)
                }
            }
            // msp_cls
            2 => {
                let [i] = self.args();
                let v: Vec<i32> = self
                    .movies
                    .keys()
                    .copied()
                    .filter(|k| *k >= 0 && (i == -1 || *k == i))
                    .collect();
                v.into_iter().for_each(|i| self.remove(i))
            }
            // msp_lock, msp_unlock
            4 | 5 => {
                let [i] = self.args();
                if let Some(s) = self.state.sprites.get_mut(&i) {
                    s.locked = function == 4
                }
            }
            // msp_play
            6 => {
                let [i, _] = self.args();
                if let Some(m) = self.movies.get_mut(&i) {
                    m.pause(false, now);
                    self.events.push(Event::MoviePause(false))
                }
            }
            // msp_stop
            7 => {
                let [i] = self.args();
                if let Some(m) = self.movies.get_mut(&i) {
                    m.pause(true, now);
                    self.events.push(Event::MoviePause(true))
                }
            }
            _ => self.unknown_command(0xb, function),
        }
    }
}

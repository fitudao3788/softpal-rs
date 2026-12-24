//! Obfuscation used by the `$..._LIST_` tables inside data.pac and by `access.dat`.
const KEY: u32 = 0x084D_F873 ^ 0xFF98_7DEE;

pub fn unscramble(data: &mut [u8]) {
    for (i, w) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        w[0] = w[0].rotate_left((i as u32 + 4) & 7);
        *w = (u32::from_le_bytes(*w) ^ KEY).to_le_bytes();
    }
}
pub fn scramble(data: &mut [u8]) {
    for (i, w) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *w = (u32::from_le_bytes(*w) ^ KEY).to_le_bytes();
        w[0] = w[0].rotate_right((i as u32 + 4) & 7);
    }
}
/// Decrypts in place. Tables whose first byte is not `$` are stored in the clear.
pub fn decrypt(data: &mut [u8]) {
    if data.first() == Some(&b'$') && data.len() >= 16 {
        unscramble(&mut data[16..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_words() {
        let mut d = b"$TEXT_LIST__\x39\xd6\0\0\xd9\x85\xd5\xf7".to_vec();
        decrypt(&mut d);
        assert_eq!(&d[16..], &[0, 0, 0, 0]);
    }
    #[test]
    fn plain_is_untouched() {
        let mut d = b"plain text that is longer than 16".to_vec();
        let o = d.clone();
        decrypt(&mut d);
        assert_eq!(d, o);
    }
    #[test]
    fn inverse() {
        let mut d: Vec<u8> = (0..=255).collect();
        let o = d.clone();
        scramble(&mut d);
        assert_ne!(d, o);
        unscramble(&mut d);
        assert_eq!(d, o);
    }
}

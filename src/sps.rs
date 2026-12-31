//! Reads colour information out of an H.264 sequence parameter set, so colours are converted
//! exactly as the phone's encoder intended.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorInfo {
    pub bt709: bool,
    pub full_range: bool,
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let v = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(v as u32)
    }
    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |v, _| Some((v << 1) | self.bit()?))
    }
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }
    fn se(&mut self) -> Option<i64> {
        let k = self.ue()? as i64;
        Some(if k % 2 == 0 { -(k / 2) } else { (k + 1) / 2 })
    }
}

/// `config` is the Annex B config packet (SPS + PPS). Returns None if the stream does not say.
pub fn color_info(config: &[u8]) -> Option<ColorInfo> {
    let start = config.windows(4).position(|w| w[..3] == [0, 0, 1] && w[3] & 0x1f == 7)? + 4;
    let rest = &config[start..];
    let end = rest.windows(3).position(|w| w[0] == 0 && w[1] == 0 && w[2] <= 1).unwrap_or(rest.len());

    // Remove emulation prevention bytes (00 00 03 -> 00 00).
    let mut rbsp = Vec::with_capacity(end);
    let mut zeros = 0;
    for &b in &rest[..end] {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        rbsp.push(b);
    }

    let mut r = Bits { data: &rbsp, pos: 0 };
    let profile = r.bits(8)?;
    r.bits(16)?; // constraint flags, level
    r.ue()?; // sps id
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        let chroma = r.ue()?;
        if chroma == 3 {
            r.bit()?;
        }
        r.ue()?;
        r.ue()?;
        r.bit()?;
        if r.bit()? == 1 {
            for i in 0..if chroma != 3 { 8 } else { 12 } {
                if r.bit()? == 1 {
                    let (mut last, mut next) = (8i64, 8i64);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + r.se()? + 256) % 256;
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.bit()?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()? {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?; // reference frames
    r.bit()?;
    r.ue()?; // width
    r.ue()?; // height
    if r.bit()? == 0 {
        r.bit()?;
    }
    r.bit()?;
    if r.bit()? == 1 {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    if r.bit()? == 0 {
        return None; // no VUI
    }
    if r.bit()? == 1 && r.bits(8)? == 255 {
        r.bits(32)?;
    }
    if r.bit()? == 1 {
        r.bit()?;
    }
    if r.bit()? == 0 {
        return None; // no video signal type
    }
    r.bits(3)?;
    let full_range = r.bit()? == 1;
    if r.bit()? == 0 {
        return Some(ColorInfo { bt709: false, full_range });
    }
    r.bits(16)?; // primaries, transfer
    let matrix = r.bits(8)?;
    Some(ColorInfo { bt709: matrix == 1, full_range })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a baseline SPS bit by bit, so the parser is checked against the spec's layout.
    struct W(Vec<u8>, usize);
    impl W {
        fn bits(&mut self, v: u32, n: u32) {
            for i in (0..n).rev() {
                if self.1.is_multiple_of(8) {
                    self.0.push(0);
                }
                *self.0.last_mut().unwrap() |= (((v >> i) & 1) as u8) << (7 - self.1 % 8);
                self.1 += 1;
            }
        }
        fn ue(&mut self, v: u32) {
            let n = 32 - (v + 1).leading_zeros();
            self.bits(0, n - 1);
            self.bits(v + 1, n);
        }
    }

    fn sps(vui: Option<(u32, u32)>) -> Vec<u8> {
        let mut w = W(vec![0, 0, 0, 1, 0x67], 0);
        w.1 = 40;
        w.bits(66, 8);
        w.bits(0xC028, 16);
        w.ue(0); // sps id
        w.ue(0); // frame num
        w.ue(2); // poc type
        w.ue(1); // refs
        w.bits(0, 1);
        w.ue(44);
        w.ue(99);
        w.bits(1, 1); // frame_mbs_only
        w.bits(1, 1);
        w.bits(1, 1); // cropping
        for v in [0, 3, 0, 0] {
            w.ue(v);
        }
        match vui {
            None => w.bits(0, 1),
            Some((range, matrix)) => {
                w.bits(1, 1);
                w.bits(0, 1); // aspect
                w.bits(0, 1); // overscan
                w.bits(1, 1); // signal type
                w.bits(5, 3);
                w.bits(range, 1);
                w.bits(1, 1); // colour description
                w.bits(1, 8);
                w.bits(1, 8);
                w.bits(matrix, 8);
                w.bits(0, 4);
            }
        }
        w.bits(1, 1);
        w.0.extend([0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]); // PPS
        w.0
    }

    #[test]
    fn reads_vui() {
        assert_eq!(color_info(&sps(Some((0, 1)))), Some(ColorInfo { bt709: true, full_range: false }));
        assert_eq!(color_info(&sps(Some((1, 6)))), Some(ColorInfo { bt709: false, full_range: true }));
        assert_eq!(color_info(&sps(None)), None);
    }

    #[test]
    fn garbage_is_not_a_crash() {
        assert_eq!(color_info(&[]), None);
        assert_eq!(color_info(&[0, 0, 0, 1, 0x67]), None);
        for n in 0..40 {
            let s = sps(Some((0, 1)));
            color_info(&s[..n.min(s.len())]);
        }
    }
}

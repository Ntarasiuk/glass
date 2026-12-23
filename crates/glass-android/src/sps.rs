//! The picture's size, read from an H.264 sequence parameter set: MediaCodec wants it before
//! it sees any video.

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit as u32)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0, |v, _| Some(v << 1 | self.bit()?))
    }

    /// An Exp-Golomb code.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some(((1u64 << zeros) - 1 + self.bits(zeros)? as u64) as u32)
    }

    fn se(&mut self) -> Option<i32> {
        let k = self.ue()? as i64;
        Some(if k % 2 == 0 { -(k / 2) } else { (k + 1) / 2 } as i32)
    }

    fn scaling_list(&mut self, size: usize) -> Option<()> {
        let (mut last, mut next) = (8i32, 8i32);
        for _ in 0..size {
            if next != 0 {
                next = (last + self.se()? + 256).rem_euclid(256);
            }
            if next != 0 {
                last = next;
            }
        }
        Some(())
    }
}

/// Width and height of the pictures an SPS NAL unit (no start code) describes, cropped.
pub fn size(nal: &[u8]) -> Option<(u32, u32)> {
    // 00 00 03: the 03 is only there so the bytes don't look like a start code.
    let mut data = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal.get(1..)? {
        if b == 3 && zeros >= 2 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        data.push(b);
    }
    let mut b = Bits { data: &data, at: 0 };
    let profile = b.bits(8)?;
    b.bits(16)?; // constraints, level
    b.ue()?; // id
    let mut chroma = 1;
    let mut planes = false;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        chroma = b.ue()?;
        if chroma == 3 {
            planes = b.bit()? == 1;
        }
        b.ue()?; // luma depth
        b.ue()?; // chroma depth
        b.bit()?;
        if b.bit()? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if b.bit()? == 1 {
                    b.scaling_list(if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    b.ue()?; // frame number bits
    match b.ue()? {
        0 => _ = b.ue()?,
        1 => {
            b.bit()?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()?.min(255) {
                b.se()?;
            }
        }
        _ => {}
    }
    b.ue()?; // reference frames
    b.bit()?;
    let width = (b.ue()?.checked_add(1)?).checked_mul(16)?;
    let rows = b.ue()?.checked_add(1)?;
    let frames_only = b.bit()?;
    if frames_only == 0 {
        b.bit()?;
    }
    let height = rows.checked_mul(16 * (2 - frames_only))?;
    b.bit()?; // direct 8x8
    let (mut left, mut right, mut top, mut bottom) = (0, 0, 0, 0);
    if b.bit()? == 1 {
        (left, right, top, bottom) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
    }
    // Cropping counts chroma samples, and in interlaced video pairs of rows.
    let (x, y) = match (chroma, planes) {
        (1, _) => (2, 2),
        (2, _) => (2, 1),
        _ => (1, 1),
    };
    let y = y * (2 - frames_only);
    let width = width.checked_sub(left.checked_add(right)?.checked_mul(x)?)?;
    let height = height.checked_sub(top.checked_add(bottom)?.checked_mul(y)?)?;
    (width > 0 && height > 0 && width <= 16384 && height <= 16384).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes what `size` reads.
    #[derive(Default)]
    struct Out(Vec<bool>);
    impl Out {
        fn bits(mut self, v: u32, n: u32) -> Self {
            self.0.extend((0..n).rev().map(|i| v >> i & 1 == 1));
            self
        }
        fn ue(self, v: u32) -> Self {
            let n = (v + 1).ilog2();
            self.bits(0, n).bits(v + 1, n + 1)
        }
        fn nal(mut self) -> Vec<u8> {
            self.0.push(true);
            let mut out = vec![0x67];
            let raw: Vec<u8> = self.0.chunks(8).map(|c| c.iter().enumerate().fold(0, |b, (i, &on)| b | (on as u8) << (7 - i))).collect();
            for b in raw {
                if b <= 3 && out.ends_with(&[0, 0]) {
                    out.push(3);
                }
                out.push(b);
            }
            out
        }
    }

    fn sps(profile: u32, cols: u32, rows: u32, crop: Option<[u32; 4]>) -> Vec<u8> {
        let mut o = Out::default().bits(profile, 8).bits(0, 8).bits(40, 8).ue(0);
        if profile == 100 {
            o = o.ue(1).ue(0).ue(0).bits(0, 2);
        }
        o = o.ue(0).ue(2).ue(1).bits(0, 1).ue(cols - 1).ue(rows - 1).bits(1, 1).bits(1, 1);
        o = match crop {
            Some(c) => c.iter().fold(o.bits(1, 1), |o, &v| o.ue(v)),
            None => o.bits(0, 1),
        };
        o.bits(0, 1).nal()
    }

    #[test]
    fn sizes_come_out_cropped() {
        // 1080p is 68 rows of macroblocks with 8 lines cut off.
        assert_eq!(size(&sps(100, 120, 68, Some([0, 0, 0, 4]))), Some((1920, 1080)));
        assert_eq!(size(&sps(66, 40, 23, Some([0, 0, 0, 4]))), Some((640, 360)));
        assert_eq!(size(&sps(77, 80, 45, None)), Some((1280, 720)));
    }

    #[test]
    fn a_real_encoders_sps() {
        // x264, High, 1280x720.
        let nal = [0x67, 0x64, 0x00, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 0x01, 0x10, 0x00, 0x00, 0x03, 0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0xc0, 0xf1, 0x83, 0x19, 0x60];
        assert_eq!(size(&nal), Some((1280, 720)));
    }

    #[test]
    fn nonsense_is_no_size() {
        assert_eq!(size(&[]), None);
        assert_eq!(size(&[0x67, 0x64, 0, 0x1f]), None);
        assert_eq!(size(&[0x67; 40]).filter(|s| s.0 > 16384), None);
    }
}

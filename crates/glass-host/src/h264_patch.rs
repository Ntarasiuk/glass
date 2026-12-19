//! Patch frames: small screen changes without running the encoder over the whole picture.
//!
//! OpenH264 costs about the same per frame whatever changed: a blinking caret is a whole
//! frame of analysis and motion search. When only a few macroblocks differ from the last
//! picture OpenH264 coded, the host writes the frame itself instead: every macroblock is
//! skipped (copied from that picture) except the changed ones, sent as I_PCM (their exact
//! 4:2:0 samples). A patch frame is not a reference (`nal_ref_idc` 0), so OpenH264's
//! reference and the decoder's stay the same picture, and each patch carries every
//! macroblock changed since that picture.
//!
//! OpenH264's SPS has `pic_order_cnt_type` 2, which forbids two non-reference frames in a
//! row. Its SPS is rewritten to type 0 and each of its slice headers gets a
//! `pic_order_cnt_lsb`, so patch frames can follow each other.

/// Reads bits MSB first.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(b as u32)
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        (0..n).try_fold(0u32, |acc, _| Some((acc << 1) | self.bit()?))
    }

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
}

/// Writes bits MSB first.
#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    bits: usize,
}

impl Writer {
    fn with_capacity(n: usize) -> Self {
        Writer { out: Vec::with_capacity(n), bits: 0 }
    }

    fn bit(&mut self, b: u32) {
        if self.bits % 8 == 0 {
            self.out.push(0);
        }
        if b != 0 {
            *self.out.last_mut().unwrap() |= 1 << (7 - self.bits % 8);
        }
        self.bits += 1;
    }

    fn bits(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            self.bit((v >> i) & 1);
        }
    }

    fn ue(&mut self, v: u32) {
        let v1 = v as u64 + 1;
        let len = 64 - v1.leading_zeros();
        self.bits(0, len - 1);
        for i in (0..len).rev() {
            self.bit(((v1 >> i) & 1) as u32);
        }
    }

    /// Whole bytes, once aligned.
    fn bytes(&mut self, b: &[u8]) {
        debug_assert_eq!(self.bits % 8, 0);
        self.out.extend_from_slice(b);
        self.bits += b.len() * 8;
    }

    fn align_zero(&mut self) {
        while self.bits % 8 != 0 {
            self.bit(0);
        }
    }

    /// rbsp_trailing_bits.
    fn trailing(&mut self) {
        self.bit(1);
        self.align_zero();
    }

    /// The rest of `r` from its position, bit for bit.
    fn copy_rest(&mut self, r: &mut Bits) {
        while r.pos % 8 != 0 {
            match r.bit() {
                Some(b) => self.bit(b),
                None => return,
            }
        }
        if self.bits % 8 == 0 {
            let rest = &r.data[r.pos / 8..];
            self.bytes(rest);
            r.pos = r.data.len() * 8;
        } else {
            while let Some(b) = r.bit() {
                self.bit(b);
            }
        }
    }
}

fn to_rbsp(ebsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(ebsp.len());
    let mut zeros = 0;
    for &b in ebsp {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// Appends a start code, `header` and `rbsp` with emulation prevention to `out`.
fn put_nal(out: &mut Vec<u8>, header: u8, rbsp: &[u8]) {
    out.extend_from_slice(&[0, 0, 0, 1, header]);
    let mut zeros = 0;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
}

/// NAL units of an Annex B stream (payloads include the header byte).
fn nal_units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    (0..starts.len()).map(move |k| {
        let end = starts.get(k + 1).map_or(data.len(), |&s| {
            // Back over the next start code (3 bytes, and a zero of a 4-byte one).
            let mut e = s - 3;
            while e > starts[k] && data[e - 1] == 0 {
                e -= 1;
            }
            e
        });
        &data[starts[k]..end]
    })
}

/// Bits of `pic_order_cnt_lsb` (log2_max_pic_order_cnt_lsb).
const POC_BITS: u32 = 16;

/// What's known of the stream OpenH264 writes.
#[derive(Clone, Copy)]
struct Params {
    frame_num_bits: u32,
    pps_id: u32,
}

/// Rewrites OpenH264's output and writes patch frames between its frames.
pub struct Patcher {
    mbs: (usize, usize),
    params: Option<Params>,
    /// frame_num of the last reference picture.
    ref_frame_num: u32,
    /// Picture order count of the next picture (two per picture, from 0 at each IDR).
    poc: u32,
    /// The stream can't be rewritten (an SPS or PPS it doesn't understand): no patches.
    broken: bool,
}

impl Patcher {
    /// For pictures `w`×`h` (luma samples).
    pub fn new(w: usize, h: usize) -> Self {
        Patcher { mbs: (w.div_ceil(16), h.div_ceil(16)), params: None, ref_frame_num: 0, poc: 0, broken: false }
    }

    /// Patch frames can be written (OpenH264 has coded a picture they can follow).
    pub fn ready(&self) -> bool {
        self.params.is_some() && !self.broken
    }

    /// OpenH264's access unit, rewritten for patch frames to follow; `None` if it can't be
    /// (then send it as it is, and write no patch frames).
    pub fn rewrite(&mut self, au: &[u8]) -> Option<Vec<u8>> {
        if self.broken {
            return None;
        }
        let out = self.try_rewrite(au);
        if out.is_none() {
            tracing::warn!("patch frames: can't rewrite the encoder's stream; staying with full frames");
            self.broken = true;
            self.params = None;
        }
        out
    }

    fn try_rewrite(&mut self, au: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(au.len() + 64);
        let mut frame_num_bits = self.params.map(|p| p.frame_num_bits);
        let mut pps_id = self.params.map(|p| p.pps_id);
        let mut picture: Option<(bool, u32)> = None; // (idr, frame_num)
        for nal in nal_units(au) {
            let (&header, payload) = nal.split_first()?;
            match header & 0x1f {
                7 => {
                    let (rbsp, bits) = sps_to_poc0(&to_rbsp(payload))?;
                    frame_num_bits = Some(bits);
                    put_nal(&mut out, header, &rbsp);
                }
                8 => {
                    let rbsp = to_rbsp(payload);
                    let mut r = Bits { data: &rbsp, pos: 0 };
                    let id = r.ue()?;
                    r.ue()?; // seq_parameter_set_id
                    let cabac = r.bit()?;
                    let bottom_field_poc = r.bit()?;
                    if cabac != 0 || bottom_field_poc != 0 {
                        return None;
                    }
                    pps_id = Some(id);
                    out.extend_from_slice(&[0, 0, 0, 1]);
                    out.extend_from_slice(nal);
                }
                t @ (1 | 5) => {
                    let idr = t == 5;
                    let rbsp = to_rbsp(payload);
                    let mut r = Bits { data: &rbsp, pos: 0 };
                    let mut w = Writer::with_capacity(rbsp.len() + 4);
                    let first_mb = r.ue()?;
                    let slice_type = r.ue()?;
                    let pps = r.ue()?;
                    let n = frame_num_bits?;
                    let frame_num = r.bits(n)?;
                    w.ue(first_mb);
                    w.ue(slice_type);
                    w.ue(pps);
                    w.bits(frame_num, n);
                    if idr {
                        let idr_pic_id = r.ue()?;
                        w.ue(idr_pic_id);
                    }
                    if picture.is_none() {
                        if idr {
                            self.poc = 0;
                        }
                        picture = Some((idr, frame_num));
                    }
                    w.bits(self.poc % (1 << POC_BITS), POC_BITS);
                    w.copy_rest(&mut r);
                    put_nal(&mut out, header, &w.out);
                    if header >> 5 == 0 {
                        // Patch frames must follow a reference picture.
                        return None;
                    }
                }
                _ => {
                    out.extend_from_slice(&[0, 0, 0, 1]);
                    out.extend_from_slice(nal);
                }
            }
        }
        let (_, frame_num) = picture?;
        self.params = Some(Params { frame_num_bits: frame_num_bits?, pps_id: pps_id? });
        self.ref_frame_num = frame_num;
        self.poc += 2;
        Some(out)
    }

    /// A patch frame: the last reference picture with macroblocks `mbs` (raster addresses,
    /// ascending) replaced by the samples of `y`, `u`, `v` (planes `w` luma samples wide,
    /// `h` high; rows past `h` repeat the last).
    pub fn patch(&mut self, mbs: &[u32], (y, u, v): (&[u8], &[u8], &[u8]), (w, h): (usize, usize)) -> Option<Vec<u8>> {
        let p = self.params.filter(|_| !self.broken)?;
        let (mbw, mbh) = self.mbs;
        let total = (mbw * mbh) as u32;
        let mut wr = Writer::with_capacity(mbs.len() * 390 + 32);
        // Slice header (P, not a reference).
        wr.ue(0); // first_mb_in_slice
        wr.ue(5); // slice_type: P, all slices
        wr.ue(p.pps_id);
        wr.bits((self.ref_frame_num + 1) % (1 << p.frame_num_bits), p.frame_num_bits);
        wr.bits(self.poc % (1 << POC_BITS), POC_BITS);
        wr.bit(0); // num_ref_idx_active_override_flag
        wr.bit(0); // ref_pic_list_modification_flag_l0
        // nal_ref_idc 0: no dec_ref_pic_marking. CAVLC: no cabac_init_idc.
        wr.ue(0); // slice_qp_delta (se 0)
        wr.ue(1); // disable_deblocking_filter_idc: off, so skipped pixels stay exact
        let (cw, chh) = (w / 2, h / 2);
        let mut next = 0u32;
        for &mb in mbs {
            if mb >= total || mb < next {
                return None;
            }
            wr.ue(mb - next); // mb_skip_run
            wr.ue(30); // mb_type: I_PCM in a P slice
            wr.align_zero();
            let (mx, my) = ((mb as usize % mbw) * 16, (mb as usize / mbw) * 16);
            let mut row = [0u8; 16];
            for dy in 0..16 {
                let yy = (my + dy).min(h - 1);
                for (dx, s) in row.iter_mut().enumerate() {
                    *s = y[yy * w + (mx + dx).min(w - 1)].max(1);
                }
                wr.bytes(&row);
            }
            for plane in [u, v] {
                let mut row = [0u8; 8];
                for dy in 0..8 {
                    let yy = (my / 2 + dy).min(chh - 1);
                    for (dx, s) in row.iter_mut().enumerate() {
                        *s = plane[yy * cw + (mx / 2 + dx).min(cw - 1)].max(1);
                    }
                    wr.bytes(&row);
                }
            }
            next = mb + 1;
        }
        if next < total {
            wr.ue(total - next);
        }
        wr.trailing();
        let mut out = Vec::with_capacity(wr.out.len() + 16);
        put_nal(&mut out, 0x01, &wr.out); // nal_ref_idc 0, non-IDR slice
        self.poc += 2;
        Some(out)
    }
}

/// The SPS RBSP with `pic_order_cnt_type` 0 (and [`POC_BITS`] of lsb), and its
/// log2_max_frame_num. Only Baseline/Main-style SPSs (no chroma_format_idc) are handled.
fn sps_to_poc0(rbsp: &[u8]) -> Option<(Vec<u8>, u32)> {
    let mut r = Bits { data: rbsp, pos: 0 };
    let mut w = Writer::with_capacity(rbsp.len() + 4);
    let profile = r.bits(8)?;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        return None;
    }
    w.bits(profile, 8);
    w.bits(r.bits(16)?, 16);
    w.ue(r.ue()?); // seq_parameter_set_id
    let log2_frame_num = r.ue()?;
    w.ue(log2_frame_num);
    match r.ue()? {
        // Already type 0 with enough bits would need no rewrite, but OpenH264 writes 2.
        2 => {}
        _ => return None,
    }
    w.ue(0);
    w.ue(POC_BITS - 4);
    w.copy_rest(&mut r);
    Some((w.out, log2_frame_num + 4))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_and_reader_agree() {
        let mut w = Writer::default();
        for v in [0, 1, 2, 30, 255, 8159, 100_000] {
            w.ue(v);
        }
        w.bits(0b101, 3);
        w.trailing();
        let mut r = Bits { data: &w.out, pos: 0 };
        for v in [0, 1, 2, 30, 255, 8159, 100_000] {
            assert_eq!(r.ue(), Some(v));
        }
        assert_eq!(r.bits(3), Some(0b101));
    }

    #[test]
    fn emulation_prevention_round_trips() {
        let rbsp = [0, 0, 1, 0, 0, 0, 0, 0, 3, 7];
        let mut nal = Vec::new();
        put_nal(&mut nal, 0x67, &rbsp);
        assert_eq!(to_rbsp(&nal[5..]), rbsp);
        assert!(!nal[5..].windows(3).any(|w| w[0] == 0 && w[1] == 0 && w[2] <= 2));
    }
}

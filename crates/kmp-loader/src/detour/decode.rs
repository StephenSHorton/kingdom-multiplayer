//! Minimal x64 instruction length decoder, enough for function prologues.
//!
//! It knows the common one-byte and 0F-prefixed opcodes MSVC/IL2CPP emits at function entry
//! (moves to the home area, push/pop, sub/add rsp, lea, mov, test/cmp, movzx, SSE moves,
//! calls and jumps). Anything else returns `None`, and the hook engine then refuses to hook.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// Falls through to the next instruction.
    Normal,
    /// `ret` / `ret imm16`.
    Ret,
    /// `int3`, `ud2`, `hlt`: never part of a hookable prologue.
    Trap,
    /// Relative branch with an 8-bit displacement (`jcc rel8`, `jmp rel8`, `loop`, `jrcxz`).
    Rel8,
    /// `call rel32`.
    Call32,
    /// `jmp rel32`.
    Jmp32,
    /// `jcc rel32` (0F 8x).
    Jcc32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Insn {
    pub len: usize,
    pub flow: Flow,
    /// Offset (inside the instruction) of a RIP-relative disp32 operand, if any.
    pub rip_disp: Option<usize>,
    /// Offset of the rel8/rel32 branch displacement, if `flow` is a relative branch.
    pub rel_off: Option<usize>,
}

const MAX_LEN: usize = 15;

/// Decodes one instruction at the start of `code`.
pub fn decode(code: &[u8]) -> Option<Insn> {
    let mut i = 0usize;
    let mut opsize16 = false;
    let mut rex_w = false;
    let at = |i: usize| code.get(i).copied();

    // Legacy prefixes.
    loop {
        match at(i)? {
            0x66 => opsize16 = true,
            0x67 | 0xF0 | 0xF2 | 0xF3 | 0x2E | 0x36 | 0x3E | 0x26 | 0x64 | 0x65 => {}
            _ => break,
        }
        i += 1;
        if i >= MAX_LEN {
            return None;
        }
    }
    // REX (must directly precede the opcode).
    if let Some(b @ 0x40..=0x4F) = at(i) {
        rex_w = b & 0x08 != 0;
        i += 1;
    }
    let op = at(i)?;
    i += 1;
    let immz = if opsize16 { 2 } else { 4 };

    let mut flow = Flow::Normal;
    let mut rel_off = None;
    let (has_modrm, imm): (bool, usize);

    match op {
        0x0F => return decode_0f(code, i, opsize16),
        // ALU r/m forms.
        0x00..=0x3F if op & 7 <= 3 && !matches!(op, 0x26 | 0x2E | 0x36 | 0x3E) => {
            has_modrm = true;
            imm = 0;
        }
        0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
            has_modrm = false;
            imm = 1;
        }
        0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
            has_modrm = false;
            imm = immz;
        }
        0x50..=0x5F => {
            has_modrm = false;
            imm = 0;
        }
        0x63 => {
            has_modrm = true;
            imm = 0;
        }
        0x68 => {
            has_modrm = false;
            imm = immz;
        }
        0x69 => {
            has_modrm = true;
            imm = immz;
        }
        0x6A => {
            has_modrm = false;
            imm = 1;
        }
        0x6B => {
            has_modrm = true;
            imm = 1;
        }
        0x70..=0x7F | 0xEB | 0xE0..=0xE3 => {
            flow = Flow::Rel8;
            rel_off = Some(i);
            has_modrm = false;
            imm = 1;
        }
        0x80 | 0x82 | 0x83 => {
            has_modrm = true;
            imm = 1;
        }
        0x81 => {
            has_modrm = true;
            imm = immz;
        }
        0x84..=0x8F => {
            has_modrm = true;
            imm = 0;
        }
        0x90..=0x99 | 0x9C | 0x9D | 0xA4..=0xA7 | 0xAA..=0xAF => {
            has_modrm = false;
            imm = 0;
        }
        0xA8 => {
            has_modrm = false;
            imm = 1;
        }
        0xA9 => {
            has_modrm = false;
            imm = immz;
        }
        0xB0..=0xB7 => {
            has_modrm = false;
            imm = 1;
        }
        0xB8..=0xBF => {
            has_modrm = false;
            imm = if rex_w { 8 } else { immz };
        }
        0xC0 | 0xC1 | 0xC6 => {
            has_modrm = true;
            imm = 1;
        }
        0xC7 => {
            has_modrm = true;
            imm = immz;
        }
        0xC2 => {
            flow = Flow::Ret;
            has_modrm = false;
            imm = 2;
        }
        0xC3 => {
            flow = Flow::Ret;
            has_modrm = false;
            imm = 0;
        }
        0xCC | 0xF4 => {
            flow = Flow::Trap;
            has_modrm = false;
            imm = 0;
        }
        0xD0..=0xD3 => {
            has_modrm = true;
            imm = 0;
        }
        0xE8 => {
            flow = Flow::Call32;
            rel_off = Some(i);
            has_modrm = false;
            imm = 4;
        }
        0xE9 => {
            flow = Flow::Jmp32;
            rel_off = Some(i);
            has_modrm = false;
            imm = 4;
        }
        0xF6 | 0xF7 => {
            // test r/m, imm has /0 and /1; the other forms have no immediate.
            let reg = (at(i)? >> 3) & 7;
            has_modrm = true;
            imm = if reg <= 1 {
                if op == 0xF6 {
                    1
                } else {
                    immz
                }
            } else {
                0
            };
        }
        0xFE | 0xFF => {
            has_modrm = true;
            imm = 0;
        }
        _ => return None,
    }

    let mut rip_disp = None;
    if has_modrm {
        let (n, rip) = modrm_len(code, i)?;
        if rip {
            rip_disp = Some(i + 1);
        }
        i += n;
    }
    i += imm;
    if i > MAX_LEN || i > code.len() {
        return None;
    }
    Some(Insn { len: i, flow, rip_disp, rel_off })
}

fn decode_0f(code: &[u8], mut i: usize, _opsize16: bool) -> Option<Insn> {
    let op = *code.get(i)?;
    i += 1;
    let mut flow = Flow::Normal;
    let mut rel_off = None;
    let (has_modrm, imm): (bool, usize) = match op {
        0x0B => {
            flow = Flow::Trap;
            (false, 0)
        }
        0x0D | 0x18..=0x1F => (true, 0), // prefetch / hint nops
        0x10..=0x17 | 0x28..=0x2F => (true, 0),
        0x40..=0x4F => (true, 0), // cmovcc
        0x50..=0x6F => (true, 0), // SSE arithmetic / moves
        0x70 | 0xC6 | 0xBA => (true, 1),
        0x74..=0x76 | 0x7E | 0x7F => (true, 0),
        0x80..=0x8F => {
            flow = Flow::Jcc32;
            rel_off = Some(i);
            (false, 4)
        }
        0x90..=0x9F => (true, 0), // setcc
        0xA2 => (false, 0),       // cpuid
        0xA3 | 0xAB | 0xAF | 0xB3 | 0xBB | 0xBC | 0xBD => (true, 0),
        0xB0 | 0xB1 | 0xB6 | 0xB7 | 0xBE | 0xBF | 0xC0 | 0xC1 => (true, 0),
        0xD6 | 0xEF | 0xD4 | 0xDB | 0xEB | 0xFE | 0xFA | 0xFB => (true, 0),
        _ => return None,
    };
    let mut rip_disp = None;
    if has_modrm {
        let (n, rip) = modrm_len(code, i)?;
        if rip {
            rip_disp = Some(i + 1);
        }
        i += n;
    }
    i += imm;
    if i > MAX_LEN || i > code.len() {
        return None;
    }
    Some(Insn { len: i, flow, rip_disp, rel_off })
}

/// Length of ModRM + SIB + displacement starting at `code[i]`, and whether it is RIP-relative.
fn modrm_len(code: &[u8], i: usize) -> Option<(usize, bool)> {
    let modrm = *code.get(i)?;
    let md = modrm >> 6;
    let rm = modrm & 7;
    if md == 3 {
        return Some((1, false));
    }
    let mut n = 1;
    let mut rip = false;
    if rm == 4 {
        let sib = *code.get(i + 1)?;
        n += 1;
        if md == 0 && sib & 7 == 5 {
            n += 4;
        }
    } else if md == 0 && rm == 5 {
        n += 4;
        rip = true;
    }
    match md {
        1 => n += 1,
        2 => n += 4,
        _ => {}
    }
    Some((n, rip))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn len(b: &[u8]) -> usize {
        decode(b).unwrap_or_else(|| panic!("undecodable {:02x?}", b)).len
    }

    // Synthetic MSVC-style prologues (hand-assembled, not copied from any game binary).
    #[test]
    fn home_area_moves() {
        assert_eq!(len(&[0x48, 0x89, 0x4C, 0x24, 0x08]), 5); // mov [rsp+8], rcx
        assert_eq!(len(&[0x48, 0x89, 0x54, 0x24, 0x10]), 5); // mov [rsp+10h], rdx
        assert_eq!(len(&[0x4C, 0x89, 0x44, 0x24, 0x18]), 5); // mov [rsp+18h], r8
        assert_eq!(len(&[0x89, 0x54, 0x24, 0x10]), 4); // mov [rsp+10h], edx
        assert_eq!(len(&[0x44, 0x88, 0x44, 0x24, 0x18]), 5); // mov [rsp+18h], r8b
    }

    #[test]
    fn push_sub_lea() {
        assert_eq!(len(&[0x57]), 1); // push rdi
        assert_eq!(len(&[0x41, 0x56]), 2); // push r14
        assert_eq!(len(&[0x48, 0x83, 0xEC, 0x28]), 4); // sub rsp, 28h
        assert_eq!(len(&[0x48, 0x81, 0xEC, 0x00, 0x02, 0x00, 0x00]), 7); // sub rsp, 200h
        assert_eq!(len(&[0x48, 0x8D, 0x7C, 0x24, 0x20]), 5); // lea rdi, [rsp+20h]
        assert_eq!(len(&[0xB9, 0x10, 0x00, 0x00, 0x00]), 5); // mov ecx, 10h
        assert_eq!(len(&[0xF3, 0xAB]), 2); // rep stosd
        assert_eq!(len(&[0xF3, 0x48, 0xAB]), 3); // rep stosq
    }

    #[test]
    fn rip_relative_detected() {
        // lea rdx, [rip+0x11223344]
        let i = decode(&[0x48, 0x8D, 0x15, 0x44, 0x33, 0x22, 0x11]).unwrap();
        assert_eq!(i.len, 7);
        assert_eq!(i.rip_disp, Some(3));
        // movzx eax, byte [rip+disp32]
        let i = decode(&[0x0F, 0xB6, 0x05, 1, 2, 3, 4]).unwrap();
        assert_eq!(i.len, 7);
        assert_eq!(i.rip_disp, Some(3));
        // cmp byte [rip+disp32], 0  (imm after disp)
        let i = decode(&[0x80, 0x3D, 1, 2, 3, 4, 0]).unwrap();
        assert_eq!(i.len, 7);
        assert_eq!(i.rip_disp, Some(2));
        // mov rax, [rip+disp32]
        let i = decode(&[0x48, 0x8B, 0x05, 1, 2, 3, 4]).unwrap();
        assert_eq!((i.len, i.rip_disp), (7, Some(3)));
        // sib with no base: mov eax, [rcx*4+disp32] is NOT rip-relative
        let i = decode(&[0x8B, 0x04, 0x8D, 1, 2, 3, 4]).unwrap();
        assert_eq!((i.len, i.rip_disp), (7, None));
    }

    #[test]
    fn branches() {
        assert_eq!(decode(&[0xE8, 0, 0, 0, 0]).unwrap().flow, Flow::Call32);
        assert_eq!(decode(&[0xE9, 0, 0, 0, 0]).unwrap().flow, Flow::Jmp32);
        assert_eq!(decode(&[0x74, 0x05]).unwrap().flow, Flow::Rel8);
        assert_eq!(decode(&[0xEB, 0x05]).unwrap().flow, Flow::Rel8);
        let j = decode(&[0x0F, 0x84, 1, 0, 0, 0]).unwrap();
        assert_eq!((j.len, j.flow, j.rel_off), (6, Flow::Jcc32, Some(2)));
        assert_eq!(decode(&[0xC3]).unwrap().flow, Flow::Ret);
        assert_eq!(decode(&[0xCC]).unwrap().flow, Flow::Trap);
        // jmp [rip+0] (absolute indirect)
        let i = decode(&[0xFF, 0x25, 0, 0, 0, 0]).unwrap();
        assert_eq!((i.len, i.rip_disp), (6, Some(2)));
    }

    #[test]
    fn misc_forms() {
        assert_eq!(len(&[0x48, 0xB8, 1, 2, 3, 4, 5, 6, 7, 8]), 10); // mov rax, imm64
        assert_eq!(len(&[0x66, 0xB8, 1, 2]), 4); // mov ax, imm16
        assert_eq!(len(&[0x48, 0x8B, 0x44, 0x24, 0x40]), 5); // mov rax, [rsp+40h]
        assert_eq!(len(&[0x0F, 0xB6, 0x40, 0x20]), 4); // movzx eax, byte [rax+20h]
        assert_eq!(len(&[0x88, 0x44, 0x24, 0x20]), 4); // mov [rsp+20h], al
        assert_eq!(len(&[0x85, 0xC0]), 2); // test eax, eax
        assert_eq!(len(&[0xF6, 0x41, 0x10, 0x01]), 4); // test byte [rcx+10h], 1
        assert_eq!(len(&[0xF7, 0xD8]), 2); // neg eax
        assert_eq!(len(&[0x0F, 0x29, 0x74, 0x24, 0x20]), 5); // movaps [rsp+20h], xmm6
        assert_eq!(len(&[0x48, 0x8B, 0x84, 0x24, 0x00, 0x01, 0x00, 0x00]), 8); // mov rax,[rsp+100h]
        assert_eq!(len(&[0x40, 0x53]), 2); // push rbx (rex)
        assert_eq!(len(&[0x33, 0xC9]), 2); // xor ecx, ecx
    }

    #[test]
    fn refuses_unknown() {
        assert!(decode(&[0xC4, 0xE2, 0x79, 0x18, 0x00]).is_none()); // VEX
        assert!(decode(&[0x0F, 0x38, 0x00, 0xC0]).is_none()); // 0F38 map
        assert!(decode(&[0x48]).is_none()); // truncated
        assert!(decode(&[]).is_none());
    }
}

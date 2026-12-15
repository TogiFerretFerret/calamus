//! Experimental page envelope, not a finalized database file format.
//!
//! Layout: magic (4), version (2), kind (2), page id (8), generation (8),
//! payload length (4), CRC32C (4), payload and zero padding.
//! All header integers are little-endian. CRC covers the entire page with
//! the checksum field treated as zero.

use calamus_types::{Generation, PageId};

pub const HEADER_LEN: usize = 32;
pub const DEFAULT_PAGE_SIZE: usize = 4096;
const MAGIC: &[u8; 4] = b"CLMS";
const VERSION: u16 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Header {
    pub kind: u16,
    pub id: PageId,
    pub generation: Generation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageError {
    Size,
    Magic,
    Version,
    Checksum,
    Length,
    Padding,
}

const fn tables()->[[u32;256];8]{
    let mut t=[[0;256];8];let mut i=0;
    while i<256{let mut c=i as u32;let mut j=0;while j<8{c=(c>>1)^(0x82f63b78 & 0u32.wrapping_sub(c&1));j+=1;}t[0][i]=c;i+=1;}
    let mut n=1;while n<8{let mut i=0;while i<256{let c=t[n-1][i];t[n][i]=(c>>8)^t[0][(c&255) as usize];i+=1;}n+=1;}t
}
const CRC:[[u32;256];8]=tables();
fn extend(mut crc:u32,bytes:&[u8])->u32{
    let (chunks,remainder)=bytes.as_chunks::<8>();
    for b in chunks{
        let a=u32::from_le_bytes(b[..4].try_into().unwrap())^crc;
        crc=CRC[7][(a&255) as usize]^CRC[6][((a>>8)&255) as usize]^CRC[5][((a>>16)&255) as usize]^CRC[4][(a>>24) as usize]^CRC[3][b[4] as usize]^CRC[2][b[5] as usize]^CRC[1][b[6] as usize]^CRC[0][b[7] as usize];
    }
    for &b in remainder{crc=(crc>>8)^CRC[0][((crc^u32::from(b))&255) as usize];}crc
}
fn checksum(page:&[u8])->u32{
    let start=page.len().min(28);let end=page.len().min(32);
    !extend(extend(extend(!0,&page[..start]),&[0;4][..end-start]),&page[end..])
}

pub fn encode(page: &mut [u8], header: Header, payload: &[u8]) -> Result<(), PageError> {
    if page.len() < HEADER_LEN {
        return Err(PageError::Size);
    }
    if payload.len() > page.len() - HEADER_LEN {
        return Err(PageError::Length);
    }
    let len = u32::try_from(payload.len()).map_err(|_| PageError::Length)?;
    page.fill(0);
    page[..4].copy_from_slice(MAGIC);
    page[4..6].copy_from_slice(&VERSION.to_le_bytes());
    page[6..8].copy_from_slice(&header.kind.to_le_bytes());
    page[8..16].copy_from_slice(&header.id.0.to_le_bytes());
    page[16..24].copy_from_slice(&header.generation.0.to_le_bytes());
    page[24..28].copy_from_slice(&len.to_le_bytes());
    page[HEADER_LEN..HEADER_LEN + payload.len()].copy_from_slice(payload);
    let crc = checksum(page);
    page[28..32].copy_from_slice(&crc.to_le_bytes());
    Ok(())
}

pub fn decode(page: &[u8]) -> Result<(Header, &[u8]), PageError> {
    if page.len() < HEADER_LEN {
        return Err(PageError::Size);
    }
    if &page[..4] != MAGIC {
        return Err(PageError::Magic);
    }
    if u16::from_le_bytes([page[4], page[5]]) != VERSION {
        return Err(PageError::Version);
    }
    let stored = u32::from_le_bytes(page[28..32].try_into().unwrap());
    if stored != checksum(page) {
        return Err(PageError::Checksum);
    }
    let len = u32::from_le_bytes(page[24..28].try_into().unwrap()) as usize;
    let end = HEADER_LEN.checked_add(len).ok_or(PageError::Length)?;
    if end > page.len() {
        return Err(PageError::Length);
    }
    if page[end..].iter().any(|&byte| byte != 0) {
        return Err(PageError::Padding);
    }
    Ok((
        Header {
            kind: u16::from_le_bytes([page[6], page[7]]),
            id: PageId(u64::from_le_bytes(page[8..16].try_into().unwrap())),
            generation: Generation(u64::from_le_bytes(page[16..24].try_into().unwrap())),
        },
        &page[HEADER_LEN..end],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_reference_vector() {
        assert_eq!(checksum(b"123456789"), 0xe306_9283);
    }

    #[test]
    fn roundtrip_and_corruption() {
        let header = Header { kind: 1, id: PageId(17), generation: Generation(3) };
        let mut page = [0; DEFAULT_PAGE_SIZE];
        encode(&mut page, header, b"calamus").unwrap();
        assert_eq!(decode(&page), Ok((header, b"calamus".as_slice())));
        page[HEADER_LEN] ^= 1;
        assert_eq!(decode(&page), Err(PageError::Checksum));
    }

    #[test]
    fn rejects_short_and_oversized() {
        let header = Header { kind: 0, id: PageId(0), generation: Generation(0) };
        assert_eq!(decode(&[0; 31]), Err(PageError::Size));
        assert_eq!(encode(&mut [0; 32], header, b"x"), Err(PageError::Length));
    }
}

#[cfg(test)]
mod golden {
    use super::*;
    #[test]
    fn envelope_v0_golden_bytes(){
        let expected:[u8;64]=[67,76,77,83,0,0,20,0,4,0,0,0,0,0,0,0,7,0,0,0,0,0,0,0,3,0,0,0,14,77,183,64,97,98,99,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0];
        let header=Header{kind:20,id:PageId(4),generation:Generation(7)};
        let mut page=[0;64];encode(&mut page,header,b"abc").unwrap();assert_eq!(page,expected);
        assert_eq!(decode(&expected),Ok((header,b"abc".as_slice())));
    }
}

#[cfg(test)]
mod differential_crc{
    use super::*;
    #[test] fn slicing_matches_bitwise(){
        for n in 0..513{
            let p:Vec<_>=(0..n).map(|i|(i*71+n*13) as u8).collect();
            let mut c=!0u32;
            for (i,b) in p.iter().enumerate(){c^=u32::from(if (28..32).contains(&i){0}else{*b});for _ in 0..8{c=(c>>1)^(0x82f63b78&0u32.wrapping_sub(c&1));}}
            assert_eq!(checksum(&p),!c);
        }
    }
}

/// CRC32C over arbitrary bytes (no page-envelope field substitution).
pub fn crc32c(bytes:&[u8])->u32{!extend(!0,bytes)}

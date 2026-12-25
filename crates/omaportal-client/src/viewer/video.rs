//! What compressed video says about itself, whoever decodes it.
use super::system::codec::{Decoder, Frame};
use crate::protocol::Size;
use anyhow::{Result, ensure};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Codec {
    H264,
    Hevc,
}

impl std::fmt::Display for Codec {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(["H.264", "HEVC"][*self as usize])
    }
}

// The kinds of units in a packet. Annex B escaping prevents a start code
// inside a payload.
fn units(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts = data.windows(4).enumerate();
    starts.filter_map(|(i, n)| (n[..3] == [0, 0, 1]).then_some(&data[i + 3..]))
}

// Every encoder starts with parameter sets, and no H.264 unit looks like
// those of HEVC.
pub fn announced(data: &[u8]) -> Option<Codec> {
    match units(data).next()? {
        [0x40 | 0x42 | 0x46, 1, ..] => Some(Codec::Hevc),
        [kind, ..] if matches!(kind & 31, 7 | 9) => Some(Codec::H264),
        _ => None,
    }
}

// An IDR without parameter sets is not an independent replay point. Returns the
// set that says what kind of pictures follow.
pub fn restart_point(codec: Codec, data: &[u8]) -> Option<&[u8]> {
    let (mut sps, mut pps) = (None, false);
    let mut units = units(data).peekable();
    while let Some(unit) = units.next() {
        match (codec, unit[0] & 31, unit[0] >> 1 & 63) {
            (Codec::H264, 7, _) | (Codec::Hevc, _, 33) => {
                let rest = units.peek().map_or(0, |next| next.len() + 3);
                sps = Some(&unit[..unit.len() - rest]);
            }
            (Codec::H264, 8, _) | (Codec::Hevc, _, 34) => pps = true,
            (Codec::H264, 5, _) | (Codec::Hevc, _, 16..=21) => return sps.filter(|_| pps),
            (Codec::H264, 1..=4, _) | (Codec::Hevc, _, 0..=9) => return None,
            _ => {}
        }
    }
    None
}

// Synthetic 16x16 Annex B IDR with a BT.709 matrix in its SPS.
pub fn tiny() -> Result<Frame> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let packet = STANDARD.decode(
        "AAAAAWdkAAqssj2AtQICAUAAAAMAQAAADKPEiZIAAAABaOvAQyyLAAABZYiEOv7mwPmWV/gbf5L/PRgSoQ==",
    )?;
    Decoder::software()?.decode(&packet)
}

// Exercise real first-frame decode without SDL initialization or a remote session.
pub fn verify() -> Result<()> {
    let frame = tiny()?;
    ensure!(
        frame.size == Size(16, 16)
            && frame.color.0 == sdl3_sys::everything::SDL_COLORSPACE_BT709_LIMITED.0,
        "The H.264 decoder failed the BT.709 first-frame check"
    );
    Ok(())
}

#[test]
fn video_matrix() -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    verify()?;
    // Same swatch without color metadata, as on older hosts.
    let packet = STANDARD.decode(
        "AAAAAWdkAAqssj2AiAAAAwAIAAADAZR4kTJAAAAAAWjrwEMsiwAAAWWIhDr+5sD5lldV43+oFD0r+OE=",
    )?;
    let frame = Decoder::software()?.decode(&packet)?;
    assert_eq!(frame.size, Size(16, 16));
    assert_eq!(
        frame.color.0,
        sdl3_sys::everything::SDL_COLORSPACE_BT601_LIMITED.0
    );
    Ok(())
}

// The same picture from a Mac's encoder in every way we can ask for, and as
// older hosts send small windows. Colors rise and fall like in tests/video.m.
#[cfg(test)]
pub const FROM_A_MAC: [&str; 4] = [
    "AAAAASdkADKsExQRDDeBBhGagQEAg8IBCEYAAAABKO48sAAAAAEluABAAIV/qhyEg/h+wuOCVoFC71/1ZsYjzm1d\
     +rbqLs++fB6ps9km5vQL0v/CHHdfmkRgA+8jMaY7RswV3y3XZId/z5/wwiGzzYgJqDQbRZh77GHg4PXVnbHevCts\
     uOYCkODEXDZGkaRof9qjopqMgML5iIseZBD9iGC1qwCAHokSbTW8d/dPrenuYn84MUZ+WHyoIQE/R9V1/OOAWuhB\
     4yMFSusxw8bg7NCV3Xoc+llBZi2kZK5aaYjgxY8c0Vielbd7M3sLjLLNaoFw5waYhGcQ5fOC6exFDMR1GoLqEZNf\
     X2moVxQeADVibKpyyICPhRUcO/BzO8lwU0Qyd5qGbNa4v0ImmMDtqmeAAAgf8ONXke/JbhGamJDwTfDkZqWSgA==",
    "AAAAAUABDAH//wFgAAADALAAAAMAAAMAtxcCQAAAAAFCAQEBYAAAAwCwAAADAAADALegFCBBwY+IF7kWRS/8ufxP\
     6moEBAIBAAAAAUQBwHLwUyQAAAABTgEFMkdWStxcTEM/lO/FETzRQ6gBAAADAAEDAAADAAECBfXhAAsAAAMAAAMA\
     ABcgDAORPwEN/////4AAAAABKAGvBqhHjJW9vSLLPZ3ZnxrIb+R+alBi2ETr/cKgi4Tky85tVE2kCvCHZdJ7363G\
     nEibXHN5xi/BPzv2l8i39IMH9bsbAXZ+yMxqjvlTLHCEeklsQIf5a6PlMlF0kn9E7ymQX04/L7HXBO9UeYfP2J7d\
     Cx6TpxQPz/Nv/sP8D/cjT9oGf0brs2gSpGZua30FiR4GEg66AqeUq4KxcDtoGssEkirWTGzEZVZlwFIbZWs5ta/a\
     nt9T2L399HTMISsI1+HvxzNs3Fkl3bqZUs52bRykTOC68pXPVlHSBQ1fm/+w//LI79DIv7WAv+rnC46En/u36he9\
     x4fQWtAcZYiHRJsAj3O6FuuusYOzNC54e36Z/HUMfDEG4g2ZGYNTCnbpODDWdXZPiIoeiN/9HVye0fc9LdRVWqUg\
     HHVIroYYN/yGAz4SFbl1CLx2bAQxhQ3oXlhPEljgaykRRptvq1ecX/+DHRBp/zP/Yf/lcR2bPQ/PVXatn72ljL2o\
     5av4n6qrDwyQ67oSqodXee/60f3fayOLjYLTkURR3PrtnB3WT9dWSw7nqAAq3A5t7oHnktsLMFsuo656BXOb9j/c\
     73x2PWGoLjMYQRFkPfMbRdtbv3kkjs1typxGgVKZvCY3KEFzVvN5lAw8HUd7UMgvMie6FgBQjSecRjcfSnsZCO4c\
     xi+wzv/+l9wuyFkbFH+A",
    "AAAAAUABDAH//wQIAAADAL4IAAADAAC3FwJAAAAAAUIBAQQIAAADAL4IAAADAAC3kAKECDgYfEC9yLIpf+XP4n9T\
     UCAgEAgAAAABRAHAcvBTJAAAAAFOAQUyR1ZK3FxMQz+U78URPNFDqAEAAAMAAQMAAAMAAQIF9eEACwAAAwAAAwAA\
     FyoMA5E/AQ3/////gAAAAAEoAa8GqE2Olb29Iss9ndmfGshv5H5qUGLYROv9wqCLhOTLzm1UTaQK8Idl0nvfrcac\
     SJtcc3nGL8E/O/aXyLf0gwf1uprM5LDdUAaMy3vFqktp+TMQaSE/42GcSrYTJGdyBnmgzFHMf5pGaWQjAe5y4pUU\
     Wef0YjryFqe0wAdw9xE2oqXliU0h6ZoWooXVwryFqyhguIvg5ypRWFqxs/HcL+Qi9igeil57jW5ch8Wk4zmfZ+FA\
     KX33XZtAlSMzc1voLEjwMJB10BU8pVwVi4HbQNZYJJFWsmNmIyqzLgKQ2ytZza1+1Pb6nsVZBWoVLBypRqpIJo/R\
     Y9Q4KDYgyneaZZV7wnTIenhFKNmpO3dniq1/EP/TP+WATSz5IVVtIxAQVFMjk2d/JIqO/du2WC6IRflP9oarsBfS\
     BSGs2OkEvKZKjhF0T0blpAwCQaJXWzveIB6ztF45lfwl7f/zw+icZFr/6D9/2EL2/0Ba0BxliIdEmwCPc7oW666x\
     g7M0Lnh7fpn8dQx8MQbiDZkZg1MKduk4MNZ1dk+Iih6I3/0dXJ7R9z0t1FVapSAcdUiuhhg3/IYDPhIVuXUIvHZs\
     BDGFDeheWE8SWOBqOLY/tYqHO9iyKNJM1NL3AAsvY97qrNVTQ6rPkxQ98JUBW+h0LAxiP2dRabxNPIw13f81nRm4\
     uB2K9wo4kslHJzwJWdnW37P3tvEzxTyBPWt9Fv1VghJ4NUSogdmKBuH1hXLeDJDruhKqh1d57/rR/d9rI4uNgtOR\
     RFHc+u2cHdZP11ZLDueoACrcDm3ugeeS2wswWy6jrnoGSVINfVCldwKYSE4Cvmg/tHglMH3Z/jyZhdRu/SUhqXhh\
     T5LDUFQUbJcGfM+fIEpF6pCF7fX7GyIHizQ4xjpl27PZh7GVZIa8ptiIgD3piL8FRFAACt3Iuu1k0/fvmWU7EJSK\
     a4UDCwWzAJgimlvrED7DYEYdcHA9aO5jjsaLfY/WpYqlMTF9UGp67cc87AKCHDn+uNhg7+xFc7wJa62B1SdwFENV\
     o+NjEhGfoDyIoOGaSoaz7/+RtHY0s3kDIo2J50LkV6WdpBN9+uovlFi/l+cWHJ/gUIUXi09fEcwuW4VFT//kfcLs\
     hZGxR/g=",
    "AAAAASdkADKsExQRDDeBBhGbgQEAg8IBCEYAAAABKO48sAAAAAEluABAAIV/qk2DiuaeaAljlQuewWb1PJFPyVub\
     raE0rdMl/C+fB6kuXRBMe0XWcsLKPR+R+1Lbn8Nb/SbkEQ5UNBcWIg4hYLhu4mvw2Yt3kh87PSxytgrIBN1b6hcL\
     +nawinXifcaYkZbnue8ztMmff6OUHNDLJphooSFIIxriWAAe4cT+YPTPtlXWzDthz+nHWFLI7h0bN6XSyuPL2cUC\
     Vl5I6l8Vvl3n2kUU3PfrfSv4EtLSJeRjSZaXSm9ERqo4G6GfpsLhB82kiApJdIoJYuwnWXSnxDarRmQ59/nou+Gs\
     D252gQH8g8MJfhfmwFN8yFL87PglwTC4XNJ/8xdZZmJFPjY5SHk2DEPV/5ZubqRK83ggvENu01W6tAAMtIWvkKh+\
     v9kABSDiuk4=",
];
#[cfg(test)]
pub fn from_a_mac() -> Result<Vec<Frame>> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let mut decoder = Decoder::software()?;
    let mut decode = |text| decoder.decode(&STANDARD.decode(text)?);
    FROM_A_MAC.into_iter().map(&mut decode).collect()
}

#[test]
fn replay_boundaries() {
    let h264 = |data| restart_point(Codec::H264, data);
    let whole = [0, 0, 0, 1, 0x67, 2, 0, 0, 1, 0x68, 3, 0, 0, 1, 0x65];
    assert_eq!(h264(&whole), Some(&whole[4..6]));
    assert_eq!(h264(&[0, 0, 1, 0x65]), None);
    assert_eq!(h264(&[0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 1, 0x41]), None);
    assert_eq!(
        h264(&[0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 3, 1, 0x65]),
        None
    );
    let hevc = |kinds: &[u8]| {
        let unit = |kind| [0, 0, 1, kind << 1, 1];
        let data = kinds.iter().copied().flat_map(unit).collect::<Vec<_>>();
        restart_point(Codec::Hevc, &data).is_some_and(|sps| *sps == [33 << 1, 1])
    };
    assert!(hevc(&[32, 33, 34, 39, 19]) && hevc(&[32, 33, 34, 20]));
    assert!(!hevc(&[19]) && !hevc(&[32, 33, 34, 1]));
}

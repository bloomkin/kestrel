use etherparse::{
    IpNumber, IpSlice, Ipv4HeaderSlice, Ipv6HeaderSlice, TcpHeaderSlice, checksum::Sum16BitWords,
};
use std::net::IpAddr;

pub(super) fn addresses(packet: &[u8]) -> Option<(IpAddr, IpAddr)> {
    let ip = IpSlice::from_slice(packet).ok()?;
    Some((ip.source_addr(), ip.destination_addr()))
}

/// A failed translation may have modified the packet. Drop it on failure.
pub(super) fn translate(packet: &mut [u8], old: IpAddr, new: IpAddr) -> bool {
    old == new || rewrite(packet, old, new, false).is_some()
}

// RFC 1624 incremental update. This also works for a partially quoted
// transport segment in an ICMP error, where the full payload is unavailable.
fn adjust(field: &mut [u8], delta: Sum16BitWords, udp: bool) {
    let sum = delta.add_2bytes([!field[0], !field[1]]);
    let checksum = if udp {
        sum.to_ones_complement_with_no_zero()
    } else {
        sum.ones_complement()
    };
    field.copy_from_slice(&checksum.to_ne_bytes());
}

fn replace<const N: usize>(pair: &mut [u8], old: [u8; N], new: [u8; N]) -> Option<Sum16BitWords> {
    let (src, dst) = pair.split_at_mut(N);
    match (src == old, dst == old) {
        (true, false) => src.copy_from_slice(&new),
        (false, true) => dst.copy_from_slice(&new),
        _ => return None,
    }
    Some(
        Sum16BitWords::new()
            .add_slice(&old.map(|b| !b))
            .add_slice(&new),
    )
}

fn rewrite(packet: &mut [u8], old: IpAddr, new: IpAddr, quoted: bool) -> Option<()> {
    // Limit translation to ordinary, unfragmented IP datagrams.
    let (header_len, length, protocol, delta) = match (old, new) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let ip = Ipv4HeaderSlice::from_slice(packet).ok()?;
            if ip.is_fragmenting_payload() || !ip.options().is_empty() {
                return None;
            }
            let length = usize::from(ip.total_len());
            let protocol = ip.protocol();
            let delta = replace(&mut packet[12..20], a.octets(), b.octets())?;
            adjust(&mut packet[10..12], delta.clone(), false);
            (20, length, protocol, delta)
        }
        (IpAddr::V6(a), IpAddr::V6(b)) => {
            let ip = Ipv6HeaderSlice::from_slice(packet).ok()?;
            let length = 40 + usize::from(ip.payload_length());
            let protocol = ip.next_header();
            let delta = replace(&mut packet[8..40], a.octets(), b.octets())?;
            (40, length, protocol, delta)
        }
        _ => return None,
    };
    if !quoted && length != packet.len() {
        return None;
    }
    let (header, body) = packet.split_at_mut(header_len);
    let payload_len = length.checked_sub(header_len)?;
    if body.len() < 8 || payload_len < 8 {
        return None;
    }
    match protocol {
        IpNumber::TCP => {
            if payload_len < 20 {
                return None;
            }
            if !quoted {
                TcpHeaderSlice::from_slice(body).ok()?;
            }
            if body.len() >= 18 {
                adjust(&mut body[16..18], delta, false);
            }
        }
        IpNumber::UDP => {
            if usize::from(u16::from_be_bytes([body[4], body[5]])) != payload_len {
                return None;
            }
            if body[6..8] != [0, 0] {
                adjust(&mut body[6..8], delta, true);
            } else if old.is_ipv6() {
                return None;
            }
        }
        IpNumber::ICMP if old.is_ipv4() && matches!(body[0], 0 | 8) => {}
        IpNumber::IPV6_ICMP if old.is_ipv6() && matches!(body[0], 128 | 129) => {
            adjust(&mut body[2..4], delta, false);
        }
        _ => {
            let error = match protocol {
                IpNumber::ICMP => old.is_ipv4() && matches!(body[0], 3 | 11 | 12),
                IpNumber::IPV6_ICMP => old.is_ipv6() && matches!(body[0], 1..=4),
                _ => false,
            };
            if quoted || !error {
                return None;
            }
            rewrite(&mut body[8..], old, new, true)?;
            body[2..4].fill(0);
            let mut sum = Sum16BitWords::new();
            if old.is_ipv6() {
                sum = sum
                    .add_slice(&header[8..40])
                    .add_slice(&header[4..6])
                    .add_2bytes([0, protocol.0]);
            }
            let checksum = sum.add_slice(body).ones_complement();
            body[2..4].copy_from_slice(&checksum.to_ne_bytes());
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use etherparse::PacketBuilder;

    fn roundtrip(original: Vec<u8>, expected: Vec<u8>) {
        let (src, dst) = addresses(&original).unwrap();
        let (new_src, new_dst) = addresses(&expected).unwrap();
        let (old, new) = if src == new_src {
            (dst, new_dst)
        } else {
            (src, new_src)
        };
        let mut packet = original.clone();
        assert!(translate(&mut packet, old, new));
        assert_eq!(packet, expected);
        assert!(translate(&mut packet, new, old));
        assert_eq!(packet, original);
        packet.pop();
        assert!(!translate(&mut packet, old, new));
    }

    #[test]
    fn translation_matches_fresh_transport_checksums() {
        for inbound in [false, true] {
            for tcp in [false, true] {
                let build = |local| {
                    let (src, dst) = if inbound { (3, local) } else { (local, 3) };
                    let mut v4 = Vec::new();
                    let mut v6 = Vec::new();
                    for (ip, packet) in [
                        (
                            PacketBuilder::ipv4([100, 64, 0, src], [100, 64, 0, dst], 64),
                            &mut v4,
                        ),
                        (PacketBuilder::ipv6([src; 16], [dst; 16], 64), &mut v6),
                    ] {
                        if tcp {
                            ip.tcp(1234, 80, 1, 8192).write(packet, b"hello").unwrap();
                        } else {
                            ip.udp(1234, 53).write(packet, b"hello").unwrap();
                        }
                    }
                    (v4, v6)
                };
                let (v4, v6) = build(1);
                let (new4, new6) = build(2);
                roundtrip(v4, new4);
                roundtrip(v6, new6);
            }
        }
    }

    #[test]
    fn icmp_errors_translate_truncated_quotes_and_outer_checksums() {
        let v4 = |local| {
            let mut quoted = Vec::new();
            PacketBuilder::ipv4(local, [3; 4], 64)
                .tcp(1, 2, 3, 4)
                .write(&mut quoted, b"hello")
                .unwrap();
            let mut error = Vec::new();
            PacketBuilder::ipv4([4; 4], local, 64)
                .icmpv4_raw(11, 0, [0; 4])
                .write(&mut error, &quoted[..28])
                .unwrap();
            error
        };
        let v6 = |local| {
            let mut quoted = Vec::new();
            PacketBuilder::ipv6(local, [3; 16], 64)
                .udp(1, 2)
                .write(&mut quoted, b"hello")
                .unwrap();
            let mut error = Vec::new();
            PacketBuilder::ipv6([4; 16], local, 64)
                .icmpv6_raw(1, 4, [0; 4])
                .write(&mut error, &quoted[..48])
                .unwrap();
            error
        };
        roundtrip(v4([1; 4]), v4([2; 4]));
        roundtrip(v6([1; 16]), v6([2; 16]));
    }
}

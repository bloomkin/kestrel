use etherparse::{IpNumber, Ipv4Slice, PacketBuilder, UdpSlice};
use hickory_proto::{
    op::{Message, MessageType, Metadata, OpCode, ResponseCode},
    rr::{DNSClass, RData, Record},
    serialize::binary::{BinDecodable, BinDecoder},
};
use std::{
    collections::BTreeMap,
    net::{IpAddr, Ipv4Addr},
};

pub(super) const SERVER: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 100);
const MAX_PAYLOAD: u16 = (tailscale::PacketIo::MTU - 20 - 8) as u16;

pub(super) fn answer(packet: &[u8], records: &BTreeMap<String, Vec<IpAddr>>) -> Option<Vec<u8>> {
    let ip = Ipv4Slice::from_slice(packet).ok()?;
    let header = ip.header();
    if packet.len() > tailscale::PacketIo::MTU
        || usize::from(header.total_len()) != packet.len()
        || header.destination_addr() != SERVER
        || header.protocol() != IpNumber::UDP
        || ip.is_payload_fragmented()
        || !header.options().is_empty()
    {
        return None;
    }
    let udp = UdpSlice::from_slice(ip.payload().payload).ok()?;
    if udp.destination_port() != 53
        || udp.source_port() == 0
        || usize::from(udp.length()) != ip.payload().payload.len()
    {
        return None;
    }

    let payload = resolve(udp.payload(), records)?;
    let builder =
        PacketBuilder::ipv4(SERVER.octets(), header.source(), 64).udp(53, udp.source_port());
    let mut reply = Vec::with_capacity(builder.size(payload.len()));
    builder.write(&mut reply, &payload).ok()?;
    Some(reply)
}

fn resolve(payload: &[u8], records: &BTreeMap<String, Vec<IpAddr>>) -> Option<Vec<u8>> {
    let mut decoder = BinDecoder::new(payload);
    let request = Message::read(&mut decoder).ok()?;
    let [query] = request.queries.as_slice() else {
        return None;
    };
    if !decoder.is_empty()
        || request.metadata.message_type != MessageType::Query
        || request.metadata.op_code != OpCode::Query
        || request.metadata.truncation
        || request.metadata.response_code != ResponseCode::NoError
        || query.query_class != DNSClass::IN
        || request.all_sections().next().is_some()
        || request.signature.is_some()
        || request.version() != 0
    {
        return None;
    }

    let limit = request.max_payload().min(MAX_PAYLOAD);
    let mut response = Message::response(request.metadata.id, OpCode::Query);
    response.metadata = Metadata::response_from_request(&request.metadata);
    response.metadata.authoritative = true;
    if request.edns.is_some() {
        response
            .edns
            .get_or_insert_default()
            .set_max_payload(MAX_PAYLOAD);
    }
    let mut name = query.name.to_ascii();
    name.make_ascii_lowercase();
    if let Some(addresses) = records.get(name.strip_suffix('.')?) {
        for &address in addresses {
            let data = RData::from(address);
            if data.record_type() == query.query_type {
                response.add_answer(Record::from_rdata(query.name.clone(), 5, data));
            }
        }
    } else {
        response.metadata.response_code = ResponseCode::NXDomain;
    }
    response.queries = request.queries;
    let bytes = response.to_vec().ok()?;
    if bytes.len() > usize::from(limit) {
        return response.truncate().to_vec().ok();
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hickory_proto::{
        op::Query,
        rr::{Name, RecordType},
    };

    fn request(name: &str, ty: RecordType) -> Message {
        let mut msg = Message::new(123, MessageType::Query, OpCode::Query);
        msg.metadata.recursion_desired = true;
        msg.add_query(Query::query(Name::from_ascii(name).unwrap(), ty));
        msg
    }

    #[test]
    fn replies_to_the_sender_with_the_requested_address_family() {
        let client = [100, 64, 0, 1];
        let v4: IpAddr = "100.64.0.2".parse().unwrap();
        let v6: IpAddr = "fd00::2".parse().unwrap();
        let records = BTreeMap::from([("peer.test".into(), vec![v4, v6])]);
        for (ty, expected) in [(RecordType::A, v4), (RecordType::AAAA, v6)] {
            let mut query = request("Peer.TEST.", ty);
            query.edns.get_or_insert_default().set_max_payload(4096);
            let mut packet = Vec::new();
            PacketBuilder::ipv4(client, SERVER.octets(), 64)
                .udp(53001, 53)
                .write(&mut packet, &query.to_vec().unwrap())
                .unwrap();
            let reply = answer(&packet, &records).unwrap();
            let ip = Ipv4Slice::from_slice(&reply).unwrap();
            let header = ip.header().to_header();
            let udp = UdpSlice::from_slice(ip.payload().payload).unwrap();
            assert_eq!(
                (header.source, header.destination),
                (SERVER.octets(), client)
            );
            assert_eq!(header.header_checksum, header.calc_header_checksum());
            assert_eq!((udp.source_port(), udp.destination_port()), (53, 53001));
            assert_eq!(
                udp.checksum(),
                udp.to_header()
                    .calc_checksum_ipv4(&header, udp.payload())
                    .unwrap()
            );
            let response = Message::from_vec(udp.payload()).unwrap();
            assert_eq!(response.metadata.id, query.metadata.id);
            assert!(response.metadata.recursion_desired);
            assert_eq!(response.queries, query.queries);
            assert_eq!(response.answers.len(), 1);
            assert_eq!(response.answers[0].data.ip_addr(), Some(expected));
            assert!(resolve(udp.payload(), &records).is_none());
        }
    }

    #[test]
    fn distinguishes_missing_names_from_missing_records_and_rejects_multiple_questions() {
        let records = BTreeMap::from([("peer".into(), vec!["100.64.0.2".parse().unwrap()])]);
        for (name, ty, code) in [
            ("absent", RecordType::A, ResponseCode::NXDomain),
            ("peer", RecordType::AAAA, ResponseCode::NoError),
            ("peer", RecordType::ANY, ResponseCode::NoError),
        ] {
            let mut query = request(name, ty);
            let bytes = resolve(&query.to_vec().unwrap(), &records).unwrap();
            let reply = Message::from_vec(&bytes).unwrap();
            assert_eq!(reply.metadata.response_code, code);
            assert!(reply.answers.is_empty());
            query.add_query(query.queries[0].clone());
            assert!(resolve(&query.to_vec().unwrap(), &records).is_none());
        }
    }
}

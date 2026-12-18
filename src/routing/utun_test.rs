//! Exercise the real macOS interface without auth, internet traffic or production peers.
use super::*;
use etherparse::PacketBuilder;
use tokio::{
    net::UdpSocket,
    time::{Duration, timeout},
};

#[tokio::test]
#[ignore = "requires root and temporary host routes to documentation addresses"]
async fn utun_round_trip() {
    let local = Local {
        ipv4: [192, 0, 2, 201].into(),
        ipv6: "2001:db8:feed::1".parse().unwrap(),
    };
    let remote = Local {
        ipv4: [192, 0, 2, 202].into(),
        ipv6: "2001:db8:feed::2".parse().unwrap(),
    };
    let mut plan = Plan {
        primary: Some(local),
        ..Default::default()
    };
    for ip in remote.addresses() {
        plan.routes.forward.insert(ip, (1, ip));
        plan.routes.reverse.insert((1, ip), ip);
    }
    let (outgoing, mut rx) = mpsc::channel(8);
    let net = Network {
        local,
        identity: "test".into(),
        peers: Arc::default(),
        outgoing,
    };
    let (tx, mut topology) = watch::channel(Topology {
        plan: Arc::new(plan),
        networks: BTreeMap::from([(1, net)]),
        ..Default::default()
    });
    let (incoming, packets) = broadcast::channel(8);
    let (ready, mut started) = watch::channel(false);
    let run = async {
        bridge::forward(&mut topology, packets, &mut |up| {
            ready.send_replace(up);
        })
        .await
        .unwrap();
    };
    let check = async {
        started.wait_for(|ready| *ready).await.unwrap();
        for (src, dst) in remote.addresses().into_iter().zip(local.addresses()) {
            let socket = UdpSocket::bind((dst, 0)).await.unwrap();
            let port = socket.local_addr().unwrap().port();
            let mut data = Vec::new();
            match src {
                IpAddr::V4(v4) => PacketBuilder::ipv4(v4.octets(), local.ipv4.octets(), 64),
                IpAddr::V6(v6) => PacketBuilder::ipv6(v6.octets(), local.ipv6.octets(), 64),
            }
            .udp(12345, port)
            .write(&mut data, b"probe")
            .unwrap();
            incoming.send((1, data)).unwrap();
            let mut buf = [0; 32];
            let (n, sender) = socket.recv_from(&mut buf).await.unwrap();
            assert_eq!(sender.ip(), src);
            assert_eq!(&buf[..n], b"probe");
            socket.send_to(b"reply", sender).await.unwrap();
            let reply = rx.recv().await.unwrap();
            assert_eq!(packet::addresses(&reply), Some((dst, src)));
            assert!(reply.ends_with(b"reply"));
            eprintln!("utun {src} -> {dst} and reply OK");
        }
        // An ordinary TCP service must be able to accept a peer-initiated connection.
        let listener = tokio::net::TcpListener::bind((local.ipv4, 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let tcp = |seq| {
            PacketBuilder::ipv4(remote.ipv4.octets(), local.ipv4.octets(), 64)
                .tcp(23456, port, seq, 8192)
        };
        let mut syn = vec![];
        tcp(100).syn().write(&mut syn, &[]).unwrap();
        incoming.send((1, syn)).unwrap();
        let reply = rx.recv().await.unwrap();
        let headers = etherparse::SlicedPacket::from_ip(&reply).unwrap();
        let Some(etherparse::TransportSlice::Tcp(segment)) = headers.transport else {
            panic!("expected SYN-ACK")
        };
        assert!(segment.syn() && segment.ack());
        assert_eq!(segment.acknowledgment_number(), 101);
        let mut ack = vec![];
        tcp(101)
            .ack(segment.sequence_number().wrapping_add(1))
            .write(&mut ack, &[])
            .unwrap();
        incoming.send((1, ack)).unwrap();
        let (_connection, sender) = listener.accept().await.unwrap();
        assert_eq!(sender.ip(), remote.ipv4);
        eprintln!("utun TCP accept from {sender} OK");
        tx.send_replace(Topology::default());
    };
    timeout(Duration::from_secs(12), async {
        tokio::join!(run, check);
    })
    .await
    .unwrap();
}

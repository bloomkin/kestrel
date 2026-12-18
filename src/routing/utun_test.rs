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
        tx.send_replace(Topology::default());
    };
    timeout(Duration::from_secs(12), async {
        tokio::join!(run, check);
    })
    .await
    .unwrap();
}

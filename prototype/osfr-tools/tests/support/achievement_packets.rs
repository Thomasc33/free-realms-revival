//! What the server sends about an achievement, for suites that check another reply beside it.

/// A 150/x achievement packet, or the 35/16 trophy burst of a completed one.
pub fn is_achievement(packet: &[u8]) -> bool {
    packet.starts_with(&[150, 0]) || packet.starts_with(&[35, 0, 16])
}

/// `packets` up to the first achievement packet; nothing else may follow that one.
pub fn before_achievements(packets: &[Vec<u8>]) -> &[Vec<u8>] {
    let first = packets.iter().position(|packet| is_achievement(packet)).unwrap_or(packets.len());
    let (reply, news) = packets.split_at(first);
    assert!(news.iter().all(|packet| is_achievement(packet)), "only achievement news follows: {news:?}");
    reply
}

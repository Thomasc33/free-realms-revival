//! A player whose connection drops while running. A client moves the figure of another player on
//! until a pose report has bit 0 of its state byte set (`0090e470` at `0090e622`: set stores speed
//! 0), and a dropped client sends no such report. So the server sends it in the player's place.
use super::*;

/// (R) A client that runs reports its pose many times a second, and every client answers what it is
/// sent. The session itself lives on for a minute, so a short drop costs nothing but the stop.
const SILENT: Duration = Duration::from_secs(3);
const STANDS: u8 = 1;

/// Show a silent runner standing at the last reported place. The player's next report moves on.
pub(super) fn halt(session: &mut Session, world: &mut SharedWorld, sessions: &mut SessionMap) {
    if session.last_activity.elapsed() < SILENT || !world.joined.contains(&session.id) {
        return;
    }
    let Some(player) = world.players.get(session.id).filter(|player| player.movement_state & STANDS == 0) else {
        return;
    };
    let (zone, position, heading) = (player.zone, player.position, player.heading);
    let (state, unknown) = (player.movement_state | STANDS, player.movement_unknown);
    let told = world.players.update_pose_with_state(session.id, zone, position, heading, state, unknown);
    let told = told.unwrap_or_default().into_iter();
    let told = told.map(|message| Delivery { recipient: message.recipient, bytes: message.bytes }).collect();
    for delivery in world.with_rides(told) {
        // A watcher who cannot be told has a trouble of their own, which ends their own session.
        let _ = queue_delivery(session, sessions, world, delivery);
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::{SILENT, STANDS, halt};

    #[test]
    fn a_runner_whose_connection_drops_stands_still_for_the_others() {
        if !tests::test_support::bin_test_target("silent") || !t020_group_routing::fixtures_present() {
            return;
        }
        let (mut server, keys, scratch) = t020_group_routing::server_rig("silent");
        let guid = server.sessions[&keys[0]].character_guid;
        let Server { world, sessions, .. } = &mut server;
        let mut runner = sessions.remove(&keys[0]).unwrap();
        let mut told = |runner: &mut Session, sessions: &mut SessionMap| -> Vec<Vec<u8>> {
            halt(runner, world, sessions);
            let heard = f120_fishing_hour_reconnect::drain_replies(sessions.get_mut(&keys[1]).unwrap(), 1_000);
            heard.into_iter().filter(|packet| packet.get(7..9) == Some(&[125, 0])).collect()
        };
        runner.last_activity = Instant::now(); // however long the way here took
        assert!(told(&mut runner, sessions).is_empty(), "a live connection is left alone");
        runner.last_activity = Instant::now().checked_sub(SILENT).unwrap();
        let heard = told(&mut runner, sessions);
        assert_eq!(heard.len(), 1, "told once: {heard:?}");
        assert_eq!(heard[0][9..17], guid.to_le_bytes());
        assert_eq!(heard[0][heard[0].len() - 2] & STANDS, STANDS);
        assert!(told(&mut runner, sessions).is_empty(), "and only once");
        drop(server);
        let _ = fs::remove_dir_all(scratch);
    }
}

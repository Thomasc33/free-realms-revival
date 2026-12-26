//! Which movie plays which game. The server names one too (26/12), but its word only says when to begin:
//! a movie is a program, so it is chosen here, by the game's number, and read from the packs of the
//! checked download.

/// The movie of a row of `MiniGameData.txt`, as far as a game of it can be started. The table's own
/// column for it is empty.
pub fn movie(game: i32) -> Option<&'static str> {
    Some(match game {
        20 | 65..=67 => "game_chess.gfx",
        21 | 68 => "game_checkers.gfx",
        18 | 91..=100 | 335 | 336 | 375 => "game_mining.gfx",
        109 | 111 | 113 | 115 | 117 | 119 => "game_farming.gfx",
        57 | 681..=683 => "game_artifact.gfx",
        376..=381 => "game_mailsorting.gfx",
        138..=149 | 162..=171 | 362..=369 | 1047 => "game_forging.gfx",
        46 | 173..=175 | 178..=199 => "game_cooking.gfx",
        77 | 134..=137 => "game_smelting.gfx",
        727 => "game_treasurewar.gfx",
        150..=161 | 250..=261 | 350..=361 | 450..=457 => "towerdefense.gfx",
        201..=205 => "game_music.gfx",
        79 => "game_sword.gfx",
        1040 | 1042 | 1044 => "ForcePerception.gfx",
        _ => return None,
    })
}

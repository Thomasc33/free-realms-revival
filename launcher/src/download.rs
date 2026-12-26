//! Two hand-pixelled runners share the client download track. Their animation
//! never reads or mutates the installer; only the bar represents progress.
use super::*;

#[derive(Default)]
pub(super) struct Trail {
    sheet: Option<egui::TextureHandle>,
    jumped: [Option<f64>; 2],
    pace: Pace,
}

/// How fast a download goes, from its last seconds.
#[derive(Default)]
pub(super) struct Pace(std::collections::VecDeque<(f64, u64)>);

impl Pace {
    /// (R) Seconds: long enough to be calm, short enough to follow a change of the line.
    const WINDOW: f64 = 20.0;
    /// (R) Before that there is nothing to say.
    const LEAST: f64 = 4.0;

    /// `done` bytes are here at `time`.
    pub(super) fn note(&mut self, time: f64, done: u64) {
        if self.0.back().is_some_and(|&(_, last)| done < last) {
            self.0.clear(); // another part, or a file that starts again
        }
        if self.0.back().is_none_or(|&(at, _)| time - at >= 0.5) {
            self.0.push_back((time, done));
        }
        while self.0.front().is_some_and(|&(at, _)| time - at > Self::WINDOW) {
            self.0.pop_front();
        }
    }

    /// Bytes in a second. None while nothing is known, or nothing comes.
    fn speed(&self) -> Option<f64> {
        let (&(from, first), &(to, last)) = (self.0.front()?, self.0.back()?);
        (to - from >= Self::LEAST && last > first).then(|| (last - first) as f64 / (to - from))
    }

    /// "8.2 MB/s, 3 min left", or nothing yet. Short: it shares one line with the buttons.
    pub(super) fn words(&self, left: u64) -> Option<String> {
        self.speed().map(|speed| format!("{:.*} MB/s, {}", usize::from(speed < 1e7), speed / 1e6, self::left(left as f64 / speed)))
    }
}

fn left(seconds: f64) -> String {
    match seconds / 60.0 {
        minutes if minutes < 1.0 => "under 1 min left".into(),
        minutes if minutes < 90.0 => format!("{} min left", minutes.ceil()),
        minutes => format!("{} hours left", (minutes / 60.0).round()),
    }
}

/// "1.2 of 5.0 GB".
pub(super) fn amount(done: u64, total: u64) -> String {
    let (done, total) = (done.min(total) as f64, total as f64);
    match total >= 1e9 {
        true => format!("{:.1} of {:.1} GB", done / 1e9, total / 1e9),
        false => format!("{:.0} of {:.0} MB", done / 1e6, (total / 1e6).max(1.0)),
    }
}

impl Trail {
    pub(super) fn run(&mut self, ui: &mut egui::Ui, track: egui::Rect, who: usize, time: f64) {
        let sheet = self.sheet.get_or_insert_with(|| {
            let png = include_bytes!("../assets/ui/trail_runners.png");
            let rgba = image::load_from_memory(png)
                .expect("bundled runners")
                .into_rgba8();
            ui.ctx().load_texture(
                "runners",
                egui::ColorImage::from_rgba_unmultiplied([320, 80], &rgba),
                egui::TextureOptions::NEAREST,
            )
        });
        let lap = (time / 6.0 + who as f64 * 0.5).fract() as f32;
        let returning = lap >= 0.5;
        let along = 1.0 - (2.0 * lap - 1.0).abs();
        let x = track.left() + 29.0 + along * (track.width() - 58.0);
        let ground = track.top() - 28.0;
        let rise = |start: Option<f64>| {
            let t = start.map_or(1.0, |start| ((time - start) / 0.55).clamp(0.0, 1.0)) as f32;
            4.0 * t * (1.0 - t) * 42.0
        };
        // The pixie hops over the goblin when they meet.
        let lift = if who == 0 {
            (1.0 - (along - 0.5).abs() * 7.0).max(0.0) * 34.0
        } else {
            0.0
        };
        let center = egui::pos2(x, ground - rise(self.jumped[who]).max(lift));
        let rect = egui::Rect::from_center_size(center, Vec2::splat(64.0));
        let hit = ui
            .interact(rect, ui.id().with(("runner", who)), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        hit.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                if who == 0 {
                    "Jump, pixie!"
                } else {
                    "Jump, goblin!"
                },
            )
        });
        if hit.clicked() {
            self.jumped[who] = Some(time);
        }
        let frame = if rise(self.jumped[who]) > 0.0 {
            3
        } else {
            (time * 12.0) as usize % 8
        };
        let mut uv = egui::Rect::from_min_size(
            egui::pos2(frame as f32 / 8.0, who as f32 / 2.0),
            Vec2::new(0.125, 0.5),
        );
        if returning {
            std::mem::swap(&mut uv.min.x, &mut uv.max.x);
        }
        ui.painter().image(sheet.id(), rect, uv, Color32::WHITE);
        theme::focus_outline(ui, &hit);
    }

    /// Keep the pause control separate from the two runner hit targets.
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        width: f32,
        p: &Progress,
        stopping: bool,
    ) -> egui::Response {
        let time = ui.input(|i| i.time);
        let (area, _) = ui.allocate_exact_size(Vec2::new(width, 178.0), egui::Sense::hover());
        let track =
            egui::Rect::from_min_size(area.min + Vec2::new(0.0, 101.0), Vec2::new(width, 26.0));
        let ink = Color32::from_rgb(9, 31, 47);
        let gold = Color32::from_rgb(255, 203, 87);
        let amount = if p.bytes_total > 0 {
            (p.bytes_done as f32 / p.bytes_total as f32).min(1.0)
        } else {
            0.0
        };
        let painter = ui.painter();
        painter.rect_filled(track.expand(2.0), 15, ink);
        painter.rect_filled(track, 13, gold);
        let lane = track.shrink(3.0);
        painter.rect_filled(lane, 10, Color32::from_rgb(27, 63, 84));
        if amount > 0.0 {
            let mut fill = lane;
            fill.set_width(lane.width() * amount);
            painter.rect_filled(fill, 10, Color32::from_rgb(76, 169, 34));
            fill.max.y -= 5.0;
            painter.rect_filled(fill, 8, Color32::from_rgb(170, 223, 48));
            if fill.width() > 12.0 {
                painter.line_segment(
                    [
                        fill.min + Vec2::new(5.0, 4.0),
                        fill.right_top() + Vec2::new(-5.0, 4.0),
                    ],
                    egui::Stroke::new(2.0_f32, Color32::from_rgb(242, 255, 158)),
                );
            }
        }
        let known = matches!(p.phase, "Verifying" | "Downloading" | "Installing game assets into") && p.bytes_total > 0;
        let figures = known.then(|| {
            self.pace.note(time, p.bytes_done);
            let size = self::amount(p.bytes_done, p.bytes_total);
            match self.pace.speed() {
                Some(speed) => format!("{size}, {}", left(p.bytes_total.saturating_sub(p.bytes_done) as f64 / speed)),
                None => size,
            }
        });
        let caption = match p.phase {
            "Verifying" | "Downloading" => format!("Game files   {}%", (amount * 100.0) as u32),
            "Installing game assets into" if p.bytes_total > 0 => {
                format!("World assets   {}%", (amount * 100.0) as u32)
            }
            "Ready" => "Checking game assets...".into(),
            "Finishing" => "Finishing up...".into(),
            _ => "Preparing download...".into(),
        };
        let footer =
            egui::Rect::from_min_max(egui::pos2(area.left(), track.bottom() + 8.0), area.max);
        painter.rect_filled(footer, 18, ink);
        let up = if figures.is_some() { 9.0 } else { 0.0 };
        painter.text(
            footer.left_center() + Vec2::new(14.0, -up),
            egui::Align2::LEFT_CENTER,
            caption,
            theme::display(17.0),
            Color32::WHITE,
        );
        if let Some(figures) = figures {
            painter.text(
                footer.left_center() + Vec2::new(14.0, 10.0),
                egui::Align2::LEFT_CENTER,
                figures,
                egui::FontId::proportional(13.0),
                Color32::WHITE,
            );
        }
        let pause = egui::Rect::from_center_size(
            footer.right_center() - Vec2::new(47.0, 0.0),
            Vec2::new(90.0, 36.0),
        );
        let pause = ui.put(
            pause,
            egui::Button::new(
                RichText::new(if stopping { "Pausing..." } else { "Pause" })
                    .font(theme::display(17.0))
                    .color(gold),
            )
            .frame(false),
        );
        for who in [1, 0] {
            self.run(ui, track, who, time);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(33));
        pause
    }
}

impl Launcher {
    pub(super) fn download_dock(&mut self, ui: &mut egui::Ui, width: f32) {
        if let Some(job) = &self.client_job {
            let p = job.progress.lock().map(|p| p.clone()).unwrap_or_default();
            let pause = self
                .trail
                .show(ui, width, &p, job.cancel.load(Ordering::Relaxed));
            self.focus_targets
                .push((FocusTarget::PauseDownload, pause.id));
            if pause.clicked() {
                job.cancel.store(true, Ordering::Relaxed);
                // The player's own world comes along with the game, and waits with it too.
                if let Some(server) = self.server_job.as_ref().filter(|job| !job.had_server) {
                    server.cancel.store(true, Ordering::Relaxed);
                }
            }
        } else if self.download_preview {
            let p = Progress {
                phase: "Downloading",
                bytes_done: 3_150_000_000,
                bytes_total: 5_000_000_000,
                ..Default::default()
            };
            let _ = self.trail.show(ui, width, &p, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_tells_its_size_speed_and_time_left() {
        let mut pace = Pace::default();
        for second in 0..60 {
            // One MB a second, then ten.
            pace.note(second as f64, if second < 30 { second } else { 30 + (second - 30) * 10 } * 1_000_000);
            assert_eq!(pace.words(1).is_some(), second >= 4, "{second}");
        }
        assert_eq!(pace.words(2_400_000_000).unwrap(), "10 MB/s, 4 min left");
        assert_eq!(pace.words(24_000_000_000_000).unwrap(), "10 MB/s, 667 hours left");
        pace.note(60.0, 0);
        assert_eq!(pace.words(1), None, "another part starts anew");
        assert_eq!(amount(1_240_000_000, 5_000_000_000), "1.2 of 5.0 GB");
        assert_eq!(amount(125_000_000, 709_000_000), "125 of 709 MB");
    }

    #[test]
    fn tapping_either_runner_jumps_without_pausing() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut trail = Trail::default();
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    time: Some(0.0),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        assert!(!trail.show(ui, 360.0, &Progress::default(), false).clicked());
                    });
                },
            );
        };
        frame(vec![]);
        for x in [37.0, 339.0] {
            let pos = egui::pos2(x, 81.0);
            let click = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(vec![egui::Event::PointerMoved(pos), click(true)]);
            frame(vec![click(false)]);
        }
        assert_eq!(trail.jumped, [Some(0.0), Some(0.0)]);
    }
}

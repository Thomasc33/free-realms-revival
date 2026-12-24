//! Settings: the optional shared ID. Nothing here is shown while no issuer is configured.
use super::*;
use age_gate::{Age, Next};
use osfr_launcher::account_link::{self, ISSUER_URL, SignIn};

type Work = mpsc::Receiver<osfr_launcher::Result<String>>;

#[derive(Default)]
pub(crate) struct SharedId {
    /// Looked up once, when Settings opens for the first time or something changed.
    signed_in: Option<bool>,
    work: Option<Work>,
    cancel: Arc<AtomicBool>,
    /// Delete was pressed once and asks again.
    deleting: bool,
    note: String,
}

impl SharedId {
    pub(crate) fn settings(&mut self, ui: &mut egui::Ui, age: &mut Age) {
        self.show(ui, ISSUER_URL, age);
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui, issuer: &'static str, age: &mut Age) {
        if issuer.is_empty() {
            return;
        }
        if self.work.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            if let Some(result) = take_reply(&mut self.work) {
                self.note = result.unwrap_or_else(|error| error);
                self.signed_in = None;
            }
        }
        let signed_in = *self.signed_in.get_or_insert_with(|| account_link::saved(issuer).is_some());
        ui.add_space(8.0);
        ui.label(RichText::new("Shared ID (optional)").font(theme::display(22.0)));
        ui.small("Shows servers that ask for it that you are the same player as last time. Each server sees a different number, never your name or email address. You can play without it.");
        ui.horizontal_wrapped(|ui| {
            if self.work.is_some() {
                ui.label("Working... If a browser page opened, finish there.");
                if ui.button("Stop").clicked() {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                return;
            }
            if !signed_in {
                if ui.button("Sign in with your browser").clicked() {
                    self.browser(ui.ctx(), issuer, false, age);
                }
                return;
            }
            if ui.button("Add another way to sign in").clicked() {
                self.browser(ui.ctx(), issuer, true, age);
            }
            if ui.button("Copy my data").clicked() {
                let ctx = ui.ctx().clone();
                self.run(move || {
                    ctx.copy_text(account_link::my_data(issuer)?);
                    Ok("Copied everything the shared ID service holds about you.".into())
                });
            }
            if ui.button("Sign out").clicked() {
                self.run(move || account_link::sign_out(issuer).map(|()| "Signed out.".into()));
            }
            let label = if self.deleting { "Really delete my shared ID" } else { "Delete my shared ID" };
            if ui.button(label).clicked() {
                if self.deleting {
                    self.run(move || account_link::delete(issuer).map(|()| "Your shared ID is deleted.".into()));
                }
                self.deleting = !self.deleting;
            }
        });
        if !self.note.is_empty() {
            ui.small(&self.note);
        }
    }

    pub(crate) fn browser(&mut self, ctx: &egui::Context, issuer: &'static str, add: bool, age: &mut Age) {
        if !age.allows(Next::SignIn { add }) {
            return;
        }
        let session = if add { account_link::saved(issuer) } else { None };
        match SignIn::begin(issuer) {
            Ok(sign_in) => {
                ctx.open_url(egui::OpenUrl::new_tab(&sign_in.url));
                let cancel = self.cancel.clone();
                self.run(move || {
                    sign_in.finish(issuer, session.as_ref(), &cancel)?;
                    Ok(if add { "Added." } else { "Signed in." }.into())
                });
            }
            Err(error) => self.note = error,
        }
    }

    fn run(&mut self, work: impl FnOnce() -> osfr_launcher::Result<String> + Send + 'static) {
        self.cancel.store(false, Ordering::Relaxed);
        self.note.clear();
        let (sender, receiver) = mpsc::channel();
        self.work = Some(receiver);
        std::thread::spawn(move || sender.send(work()));
    }
}

impl Drop for SharedId {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_shown_without_an_issuer() {
        let height = |issuer| {
            let (ctx, mut used) = (egui::Context::default(), 0.0);
            theme::install(&ctx);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let mut page = SharedId::default();
                    page.signed_in = Some(false);
                    used = ui.scope(|ui| page.show(ui, issuer, &mut Age::default())).response.rect.height();
                });
            });
            used
        };
        assert_eq!(height(""), 0.0);
        assert!(height("https://id.example") > 40.0);
    }
}

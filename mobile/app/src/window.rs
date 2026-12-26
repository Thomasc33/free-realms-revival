//! The winit shell: Windows, macOS and Linux.
use crate::{
    app::Config,
    gpu::Options,
    input::{Key, Phase},
    surface::{Shown, Watch, instance},
};
use glam::Vec2;
use std::{sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

struct Shell {
    config: Config,
    options: Options,
    window: Option<Arc<Window>>,
    shown: Option<Shown>,
    turning: bool,
    /// The pointer, and how far it was dragged with the button down, in points.
    pointer: Vec2,
    /// What is being written, while a line of the interface has the keyboard.
    line: Option<String>,
    watch: Option<Watch>,
    dragged: f32,
    last: Instant,
    error: Option<String>,
}

pub fn run(events: EventLoop<()>, config: Config, options: Options, watch: Option<Watch>) -> Result<(), String> {
    let mut shell =
        Shell { config, options, window: None, shown: None, turning: false, pointer: Vec2::ZERO, line: None, watch, dragged: 0.0, last: Instant::now(), error: None };
    events.run_app(&mut shell).map_err(|e| e.to_string())?;
    shell.error.map_or(Ok(()), Err)
}

fn key(code: KeyCode) -> Option<Key> {
    Some(match code {
        KeyCode::KeyW | KeyCode::ArrowUp => Key::Forward,
        KeyCode::KeyS | KeyCode::ArrowDown => Key::Back,
        KeyCode::KeyA | KeyCode::ArrowLeft => Key::Left,
        KeyCode::KeyD | KeyCode::ArrowRight => Key::Right,
        KeyCode::ShiftLeft => Key::Slow,
        KeyCode::Space => Key::Jump,
        KeyCode::KeyE => Key::Act,
        KeyCode::Escape => Key::Close,
        KeyCode::Digit1 => Key::Number(1),
        KeyCode::Digit2 => Key::Number(2),
        KeyCode::Digit3 => Key::Number(3),
        KeyCode::Digit4 => Key::Number(4),
        KeyCode::Digit5 => Key::Number(5),
        KeyCode::Digit6 => Key::Number(6),
        KeyCode::Digit7 => Key::Number(7),
        KeyCode::Digit8 => Key::Number(8),
        KeyCode::Digit9 => Key::Number(9),
        _ => return None,
    })
}

impl Shell {
    fn open(&mut self, events: &ActiveEventLoop) -> Result<(), String> {
        let attributes = Window::default_attributes()
            .with_title("Free Realms")
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(events.create_window(attributes).map_err(|e| e.to_string())?);
        let surface = |instance: &wgpu::Instance| instance.create_surface(window.clone()).map_err(|e| e.to_string());
        if let Some(shown) = &mut self.shown {
            let surface = surface(&shown.instance)?;
            shown.set_surface(Some(surface));
        } else {
            let (instance, size) = (instance(), window.inner_size());
            let surface = surface(&instance)?;
            let config = self.config.clone();
            self.shown = Some(Shown::new(instance, surface, (size.width, size.height), self.options, config)?);
            if let Some(shown) = &mut self.shown {
                shown.watch = self.watch.take();
            }
        }
        self.window = Some(window);
        self.resize();
        Ok(())
    }

    fn resize(&mut self) {
        let (Some(window), Some(shown)) = (&self.window, &mut self.shown) else { return };
        let (size, scale) = (window.inner_size(), window.scale_factor() as f32);
        shown.resize(size.width, size.height, scale, [0.0; 4]);
    }
}

impl ApplicationHandler for Shell {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if let Err(error) = self.open(events) {
            log::error!("{error}");
            self.error = Some(error);
            events.exit();
        }
        self.last = Instant::now();
    }

    fn suspended(&mut self, _: &ActiveEventLoop) {
        if let Some(shown) = &mut self.shown {
            shown.set_surface(None);
            shown.app.leave();
        }
        self.window = None;
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (true, Some(shown), DeviceEvent::MouseMotion { delta: (x, y) }) = (self.turning, &mut self.shown, event) {
            let by = Vec2::new(x as f32, y as f32) * 0.6;
            self.dragged += by.length();
            shown.app.input.turn(by);
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => return events.exit(),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => return self.resize(),
            _ => {}
        }
        let Some(shown) = &mut self.shown else { return };
        let app = &mut shown.app;
        match event {
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = (now - std::mem::replace(&mut self.last, now)).as_secs_f32();
                shown.frame(dt);
                if shown.app.take_typing() {
                    self.line = Some(shown.app.ui.text().into());
                } else if shown.app.line().is_none() {
                    self.line = None;
                }
            }
            WindowEvent::Occluded(hidden) => app.hide(hidden),
            WindowEvent::Focused(false) => {
                app.input.release();
                self.turning = false;
            }
            WindowEvent::KeyboardInput { event, .. } if self.line.is_some() && event.state == ElementState::Pressed => {
                let Some(line) = &mut self.line else { return };
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => {
                        app.ui.write(line, true);
                        self.line = None;
                    }
                    PhysicalKey::Code(KeyCode::Escape) => {
                        app.ui.leave_line(line);
                        self.line = None;
                    }
                    PhysicalKey::Code(KeyCode::Backspace) => {
                        line.pop();
                        app.ui.write(line, false);
                    }
                    _ => {
                        line.extend(event.text.iter().flat_map(|text| text.chars()).filter(|c| !c.is_control()));
                        app.ui.write(line, false);
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key
                    && let Some(key) = key(code)
                {
                    app.input.key(key, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. }
                if !self.turning
                    && app.input.mouse(if state == ElementState::Pressed { Phase::Down } else { Phase::Up }, self.pointer) => {}
            WindowEvent::MouseInput { state, button: MouseButton::Left | MouseButton::Right, .. } => {
                self.turning = state == ElementState::Pressed;
                if self.turning {
                    self.dragged = 0.0;
                } else if self.dragged < 4.0 {
                    app.input.click(self.pointer);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Vec2::new(position.x as f32, position.y as f32) / app.screen.scale;
                app.input.mouse(Phase::Move, self.pointer);
            }
            WindowEvent::MouseWheel { delta, .. } => app.input.zoom(match delta {
                MouseScrollDelta::LineDelta(_, y) => -y,
                MouseScrollDelta::PixelDelta(p) => -p.y as f32 / 40.0,
            }),
            WindowEvent::Touch(touch) => {
                let phase = match touch.phase {
                    TouchPhase::Started => Phase::Down,
                    TouchPhase::Moved => Phase::Move,
                    TouchPhase::Ended => Phase::Up,
                    TouchPhase::Cancelled => Phase::Cancel,
                };
                let at = Vec2::new(touch.location.x as f32, touch.location.y as f32) / app.screen.scale;
                app.input.touch(&app.screen, touch.id, phase, at);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

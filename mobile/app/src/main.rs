//! Desktop entry point and the offscreen `--screenshot` mode.
#[cfg(any(target_os = "ios", target_os = "android"))]
fn main() {}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn main() -> std::process::ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("fr_app=info")).init();
    match desktop::run(std::env::args().skip(1)) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("free-realms: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
mod desktop {
    use fr_app::{
        app::{App, Config},
        gpu::{Gpu, Options},
        input::{Key, Phase},
        script::Script,
        sound::Out,
        surface, window,
    };
    use glam::Vec2;
    use std::{path::PathBuf, sync::Arc, time::Instant};

    const USAGE: &str = "usage: free-realms <game folder> [options]
  --save folder         play in a solo world saved there; without it, only look around
  --at x,y,z            start here (default: Cobblestone Village)
  --yaw degrees         face this way: 0 north, 90 east
  --zone name           default FabledRealms
  --sky name --hour h   this sky and time everywhere; else as the ground and the server say
  --outfit file.agr     the character's look
  --sound on|off|file.wav   play the sound, or write it to a file. On in a window to play in; off in
                        scripts and pictures
  --no-bc               decode textures as for a GPU without BC support
  --script file         play a script in a world of its own, without a window; pictures go beside it.
                        With --save it plays in a copy of that save. The save itself is never touched
  --do 'step; step'     the same, with the steps right here; --script-help lists them
  --creator             the script begins with making or choosing a character
  --window              show the script in a window and leave the game open after it
offscreen:
  --screenshot out.png  draw one picture and exit
  --size WxH            default 1920x1080
  --scale s             pixels per point, default 1
  --insets l,t,r,b      simulate a safe area, in points
  --camera p,d          pitch in degrees and distance in metres
  --turn degrees        turn the camera round the player for the picture
  --walk s              hold forward for s seconds first
  --tap x,y             tap there, in points, after the walk
  --jump                jump just before the picture
  --act s               start the action, s seconds before the picture
  --controls            show the touch controls, with a thumb on the stick
  --no-hud              nothing but the world
  --export file.pack    write the files the picture needed into one pack";

    fn numbers<const N: usize>(text: &str) -> Result<[f32; N], String> {
        let parsed: Result<Vec<f32>, _> = text.split([',', 'x']).map(|n| n.trim().parse()).collect();
        parsed.ok().and_then(|v| v.try_into().ok()).ok_or(format!("expected {N} numbers, not \"{text}\""))
    }

    struct Shot {
        path: PathBuf,
        size: [f32; 2],
        scale: f32,
        insets: [f32; 4],
        camera: [f32; 2],
        turn: f32,
        walk: f32,
        jump: bool,
        tap: Option<[f32; 2]>,
        act: f32,
        controls: bool,
        hud: bool,
        export: Option<PathBuf>,
    }

    pub fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
        let mut config = Config::default();
        let mut options = Options::default();
        let (mut picture, mut script, mut windowed, mut sound, mut creator) = (false, None, false, None, false);
        let mut shot = Shot {
            path: PathBuf::new(),
            size: [1920.0, 1080.0],
            scale: 1.0,
            insets: [0.0; 4],
            camera: [16.0, 6.5],
            turn: 0.0,
            walk: 0.0,
            jump: false,
            tap: None,
            act: 0.0,
            controls: false,
            hud: true,
            export: None,
        };
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(format!("{arg} needs a value"));
            match arg.as_str() {
                "--save" => config.save = Some(value()?.into()),
                "--at" => config.start = numbers(&value()?)?.into(),
                "--yaw" => config.yaw = numbers::<1>(&value()?)?[0].to_radians(),
                "--zone" => config.zone = value()?,
                "--sky" => config.sky = Some(value()?),
                "--hour" => config.hour = Some(numbers::<1>(&value()?)?[0].rem_euclid(24.0)),
                "--outfit" => config.outfit = value()?,
                "--sound" => {
                    let to = value()?;
                    sound = Some(match to.as_str() {
                        "on" => Some(Out::Device),
                        "off" => None,
                        _ => Some(Out::File(to.into())),
                    });
                }
                "--script" => {
                    let path = PathBuf::from(value()?);
                    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                    script = Some(Script::new(&text, path.parent().unwrap_or(&path))?);
                }
                "--do" => script = Some(Script::new(&value()?, ".".as_ref())?),
                "--window" => windowed = true,
                "--creator" => creator = true,
                "--script-help" => {
                    println!("{}", fr_app::script::HELP);
                    return Ok(());
                }
                "--no-bc" => options.no_bc = true,
                "--screenshot" => (picture, shot.path) = (true, value()?.into()),
                "--size" => shot.size = numbers(&value()?)?,
                "--scale" => [shot.scale] = numbers(&value()?)?,
                "--insets" => shot.insets = numbers(&value()?)?,
                "--camera" => shot.camera = numbers(&value()?)?,
                "--turn" => [shot.turn] = numbers(&value()?)?,
                "--walk" => [shot.walk] = numbers(&value()?)?,
                "--tap" => shot.tap = Some(numbers(&value()?)?),
                "--jump" => shot.jump = true,
                "--act" => [shot.act] = numbers(&value()?)?,
                "--controls" => shot.controls = true,
                "--no-hud" => shot.hud = false,
                "--export" => shot.export = Some(value()?.into()),
                "--help" | "-h" => {
                    println!("{USAGE}");
                    return Ok(());
                }
                _ if !arg.starts_with('-') && config.assets.as_os_str().is_empty() => config.assets = arg.into(),
                _ => return Err(format!("unknown option {arg}\n{USAGE}")),
            }
        }
        if config.assets.as_os_str().is_empty() {
            return Err(USAGE.into());
        }
        config.sound = sound.unwrap_or((script.is_none() && !picture).then_some(Out::Device));
        if let Some(script) = script {
            config.creator = creator;
            let world = fr_app::script::world(config.save.as_deref())?;
            config.save = Some(world.clone());
            let result = if windowed {
                let events = winit::event_loop::EventLoop::new().map_err(|e| e.to_string())?;
                window::run(events, config, options, Some(script.watch()))
            } else {
                play(config, options, &shot, script)
            };
            let _ = std::fs::remove_dir_all(world);
            return result;
        }
        if picture {
            config.creator = creator;
            return screenshot(config, options, &shot);
        }
        let events = winit::event_loop::EventLoop::new().map_err(|e| e.to_string())?;
        window::run(events, config, options, None)
    }

    /// Play a script by the clock, without a window.
    fn play(config: Config, options: Options, shot: &Shot, mut script: Script) -> Result<(), String> {
        let gpu = Arc::new(Gpu::new(&surface::instance(), None, options)?);
        let mut app = App::new(gpu, wgpu::TextureFormat::Rgba8Unorm, config);
        app.resize(shot.size[0] as u32, shot.size[1] as u32, shot.scale, shot.insets);
        (app.show_controls, app.show_hud) = (shot.controls, shot.hud);
        let mut last = Instant::now();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(16));
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            app.update(dt);
            if script.tick(&mut app, dt)? {
                return Ok(());
            }
        }
    }

    /// Load everything around the player, play the short script, draw one frame.
    fn screenshot(config: Config, options: Options, shot: &Shot) -> Result<(), String> {
        const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
        const DT: f32 = 1.0 / 60.0;
        let start = Instant::now();
        let gpu = Arc::new(Gpu::new(&surface::instance(), None, options)?);
        let [width, height] = shot.size.map(|v| (v as u32).clamp(1, gpu.device.limits().max_texture_dimension_2d));
        let playing = config.save.is_some();
        let mut yaw = config.yaw;
        let mut app = App::new(gpu.clone(), FORMAT, config);
        app.resize(width, height, shot.scale, shot.insets);
        let look = |app: &mut App, yaw: f32| app.look(yaw, shot.camera[0].to_radians(), shot.camera[1]);
        look(&mut app, yaw);
        (app.show_controls, app.show_hud) = (shot.controls, shot.hud);
        // A scripted walk outruns the loader, unlike a player, so it waits after every step.
        let play = |app: &mut App, seconds: f32| {
            for _ in 0..(seconds / DT).round() as u32 {
                app.update(DT);
                while !app.update(0.0) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        // A solo world runs by the clock.
        let live = |app: &mut App, seconds: f32| {
            for _ in 0..(seconds / DT) as u32 {
                app.update(DT);
                std::thread::sleep(std::time::Duration::from_secs_f32(DT));
            }
        };
        if playing {
            while !app.ready()? {
                live(&mut app, 0.1);
            }
            yaw = app.heading() + shot.turn.to_radians();
            look(&mut app, yaw);
            live(&mut app, 5.0);
        }
        play(&mut app, DT);
        let loaded = start.elapsed();
        if shot.walk > 0.0 {
            app.input.key(Key::Forward, true);
            play(&mut app, shot.walk);
        }
        if let Some(at) = shot.tap {
            app.input.release();
            app.input.click(at.into());
            live(&mut app, 0.5);
        }
        if shot.act > 0.0 {
            app.input.release();
            play(&mut app, 0.5);
            app.input.key(Key::Act, true);
            if playing { live(&mut app, shot.act) } else { play(&mut app, shot.act) }
        }
        if shot.jump {
            app.input.key(Key::Jump, true);
            play(&mut app, 0.25);
        }
        if shot.controls {
            let at = app.screen.stick_rest().center;
            app.input.touch(&app.screen, 1, Phase::Down, at);
            app.input.touch(&app.screen, 1, Phase::Move, at + Vec2::new(18.0, -40.0));
        }
        look(&mut app, if playing { yaw } else { yaw + shot.turn.to_radians() });
        let target = gpu.target(FORMAT, (width, height), 1);
        app.draw(&target.create_view(&Default::default()), (width, height));
        gpu.save_png(&target, &shot.path)?;
        println!("{}\nloaded in {:.1} s", app.summary(), loaded.as_secs_f32());
        shot.export.as_deref().map_or(Ok(()), |path| app.export(path))
    }
}

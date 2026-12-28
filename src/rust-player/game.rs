use player::{Frame, Game, Mode};

const SPEED: f32 = 3.0;
const SCENE: &str = include_str!("scene.ron");

#[derive(Default)]
struct Pilot {
    last_x: f32,
}

impl Game for Pilot {
    fn tick(&mut self, frame: &mut Frame<'_>) {
        if let Some(mut pos) = frame.position(0) {
            // Read back the position from the engine before applying this tick.
            self.last_x = pos[0];
            pos[0] = (pos[0] + frame.arrows[0] * SPEED * frame.dt).clamp(-5.0, 5.0);
            pos[2] = (pos[2] - frame.arrows[1] * SPEED * frame.dt).clamp(-3.0, 3.0);
            frame.set_position(0, pos);
        }
    }
}

fn main() -> Result<(), String> {
    let mut pilot = Pilot::default();
    let test = std::env::args().any(|arg| arg == "--test");
    let mode = if test {
        Mode::Test {
            key: "ArrowRight",
            ticks: 61,
        }
    } else {
        Mode::Desktop
    };
    player::run("Space3d | Arrow keys to move", SCENE, 4, &mut pilot, mode)?;
    if test {
        println!("After one second x={:.4}", pilot.last_x);
        assert!((pilot.last_x - SPEED.min(5.0)).abs() < 0.001);
    }
    Ok(())
}

//! Узнаёт любую игру сам: окно на весь экран и занятая видеокарта. Списка игр не нужно.

/// Эти тоже бывают на весь экран и грузят карту, но игрой не являются.
const NOT_GAMES: [&str; 22] = [
    "explorer", "tyaga", "chrome", "msedge", "firefox", "opera", "browser", "brave", "vivaldi", "vlc", "mpc-hc64", "mpc-hc", "mpc-be64", "potplayermini64", "mpv",
    "obs64", "powerpnt", "blender", "resolve", "photoshop", "applicationframehost", "lockapp",
];
/// Загрузка карты, ниже которой это скорее видео или меню.
const BUSY: f32 = 35.0;
const START: f32 = 8.0;
const END: f32 = 45.0;

/// Окно, которое закрывает весь экран: имя программы и номер процесса.
pub type Front = Option<(String, u32)>;

#[derive(Default)]
pub struct Watch {
    seen: Front,
    long: f32,
    playing: Front,
    idle: f32,
}

fn bare(exe: &str) -> &str {
    exe.strip_suffix(".exe").or(exe.strip_suffix(".EXE")).unwrap_or(exe)
}

impl Watch {
    /// Имя игры, если сейчас играют. `alive` отвечает, жив ли процесс.
    pub fn step(&mut self, front: Front, load: f32, alive: impl Fn(u32) -> bool, dt: f32) -> Option<&str> {
        let front = front.filter(|(n, _)| !NOT_GAMES.contains(&bare(n).to_lowercase().as_str()));
        if let Some(p) = &self.playing {
            // Загрузка уровня карту не занимает, а свёрнутая игра занимает: хватает чего-то одного.
            let on = alive(p.1) && (front.as_ref().is_some_and(|f| f.1 == p.1) || load >= BUSY);
            self.idle = if on { 0.0 } else { self.idle + dt };
            if self.idle > if alive(p.1) { END } else { 5.0 } {
                *self = Self::default();
            }
        }
        if front.is_some() && front == self.seen && load >= BUSY {
            self.long += dt;
            if self.long >= START {
                self.playing = front.clone();
                self.idle = 0.0;
            }
        } else {
            self.long = 0.0;
        }
        self.seen = front;
        self.playing.as_ref().map(|p| bare(&p.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(w: &mut Watch, front: Option<&str>, load: f32, alive: bool, secs: u32) -> bool {
        (0..secs).fold(false, |_, _| w.step(front.map(|n| (n.to_string(), 7)), load, |_| alive, 1.0).is_some())
    }

    #[test]
    fn game_is_noticed_and_let_go() {
        let mut w = Watch::default();
        assert!(!run(&mut w, Some("cs2.exe"), 80.0, true, 7));
        assert!(run(&mut w, Some("cs2.exe"), 80.0, true, 4));
        assert_eq!(w.step(Some(("cs2.exe".into(), 7)), 80.0, |_| true, 1.0), Some("cs2"));
        assert!(run(&mut w, Some("cs2.exe"), 2.0, true, 300), "загрузка уровня");
        assert!(run(&mut w, None, 60.0, true, 300), "свернули, но она работает");
        assert!(run(&mut w, None, 3.0, true, 40));
        assert!(!run(&mut w, None, 3.0, true, 10), "давно свёрнута и молчит");
        run(&mut w, Some("cs2.exe"), 80.0, true, 12);
        assert!(!run(&mut w, None, 3.0, false, 8), "закрыли");
    }

    #[test]
    fn video_and_desktop_are_not_games() {
        assert!(!run(&mut Watch::default(), Some("Chrome.exe"), 90.0, true, 60));
        assert!(!run(&mut Watch::default(), Some("film.exe"), 15.0, true, 60));
        assert!(!run(&mut Watch::default(), None, 95.0, true, 60));
    }
}

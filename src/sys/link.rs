//! Живое качество связи: раз в секунду меряем время соединения, пока на страницу смотрят.
use std::collections::VecDeque;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Если первый адрес закрыт в этой сети, после трёх потерь пробуем следующий.
const HOSTS: [&str; 3] = ["1.1.1.1:443", "8.8.8.8:443", "77.88.8.8:443"];
/// Страницу не рисовали столько времени: она закрыта, поток уходит.
const LEFT: Duration = Duration::from_millis(2500);
pub const WINDOW: Duration = Duration::from_secs(60);

/// Время TCP-соединения, мс. Не требует разбирать вывод ping на разных языках.
fn ping(addr: &str) -> Option<f32> {
    let a: SocketAddr = addr.parse().ok()?;
    let t = Instant::now();
    TcpStream::connect_timeout(&a, Duration::from_millis(950)).ok()?;
    Some(t.elapsed().as_secs_f32() * 1000.0)
}

pub type Probe = (Instant, Option<f32>);

#[derive(Default)]
struct Shared {
    probes: VecDeque<Probe>,
    seen: Option<Instant>,
    host: usize,
}

#[derive(Default)]
pub struct Link {
    shared: Arc<Mutex<Shared>>,
    running: Arc<AtomicBool>,
}

impl Link {
    /// Зовётся каждый кадр открытой страницы и держит замер живым. Возвращает последнюю минуту и адрес.
    pub fn watch(&self, demo: bool, wake: impl Fn() + Send + 'static) -> (Vec<Probe>, &'static str) {
        let out = {
            let mut s = self.shared.lock().unwrap();
            s.seen = Some(Instant::now());
            // Лишние секунды нужны, чтобы линия уходила за левый край, а не обрывалась.
            s.probes.retain(|p| p.0.elapsed() < WINDOW + Duration::from_secs(4));
            (s.probes.iter().copied().collect(), HOSTS[s.host].trim_end_matches(":443"))
        };
        if !self.running.swap(true, Relaxed) {
            let (shared, running) = (self.shared.clone(), self.running.clone());
            std::thread::spawn(move || {
                run(&shared, demo, wake);
                running.store(false, Relaxed);
            });
        }
        out
    }
}

fn run(shared: &Mutex<Shared>, demo: bool, wake: impl Fn()) {
    let (mut n, mut lost) = (0u32, 0);
    loop {
        let t = Instant::now();
        let host = {
            let s = shared.lock().unwrap();
            if s.seen.is_none_or(|x| x.elapsed() > LEFT) {
                return;
            }
            s.host
        };
        n += 1;
        let v = if demo { demo_ping(n) } else { ping(HOSTS[host]) };
        lost = if v.is_some() { 0 } else { lost + 1 };
        {
            let mut s = shared.lock().unwrap();
            s.probes.push_back((Instant::now(), v));
            if lost >= 3 {
                s.host = (host + 1) % HOSTS.len();
                lost = 0;
            }
        }
        wake();
        std::thread::sleep(Duration::from_secs(1).saturating_sub(t.elapsed()));
    }
}

fn demo_ping(n: u32) -> Option<f32> {
    let spike = if n % 17 == 9 { 16.0 } else { 0.0 };
    (n % 23 != 14).then(|| 14.0 + super::dns::noise(n) * 2.5 + spike)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_when_page_is_left() {
        let l = Link::default();
        l.watch(true, || {});
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(l.watch(true, || {}).0.len(), 1);
        assert!(l.running.load(Relaxed));
        std::thread::sleep(LEFT + Duration::from_millis(1300));
        assert!(!l.running.load(Relaxed));
    }
}

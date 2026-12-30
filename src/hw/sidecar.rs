//! Связь с tyaga-sensor.exe: JSON-строки из stdout, команды в stdin.
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub struct Sidecar {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    rx: Option<Receiver<Frame>>,
    link: Link,
    last_frame: Instant,
    retry_at: Option<Instant>,
    failures: u32,
    /// Мы управляли вентиляторами, а помощник умер, не вернув их: плата осталась на последней скорости.
    owned: bool,
    lost: bool,
}

impl Sidecar {
    pub fn new() -> Self {
        let mut s = Self {
            child: None,
            stdin: None,
            rx: None,
            link: Link::Starting,
            last_frame: Instant::now(),
            retry_at: None,
            failures: 0,
            owned: false,
            lost: false,
        };
        s.spawn();
        s
    }

    fn exe() -> PathBuf {
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_default();
        dir.join("sensor").join("tyaga-sensor.exe")
    }

    fn spawn(&mut self) {
        self.last_frame = Instant::now();
        self.retry_at = None;
        let exe = Self::exe();
        if !exe.exists() {
            self.link = Link::Failed("Рядом с программой нет папки sensor. Распакуйте архив целиком.".into());
            return;
        }
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let child = Command::new(&exe)
            .current_dir(exe.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        match child {
            Ok(mut c) => {
                let (tx, rx) = channel();
                let out = c.stdout.take().unwrap();
                std::thread::spawn(move || {
                    for line in BufReader::new(out).lines() {
                        let Ok(line) = line else { break };
                        if let Ok(f) = serde_json::from_str::<Frame>(&line)
                            && tx.send(f).is_err()
                        {
                            break;
                        }
                    }
                });
                self.stdin = c.stdin.take();
                self.rx = Some(rx);
                self.child = Some(c);
                self.link = Link::Starting;
            }
            Err(e) => self.fail(format!("Не запускается помощник датчиков: {e}.")),
        }
    }

    fn fail(&mut self, why: String) {
        let clean = self.stop();
        self.lost |= self.owned && !clean;
        self.owned = false;
        self.failures += 1;
        // Сначала быстро: пока помощника нет, вентиляторы стоят на последней скорости.
        let wait = if self.failures <= 5 { 1 } else { 30 };
        let tail = if self.lost { "Перезапускаю. Чтобы вернуть вентиляторы BIOS, перезагрузите ПК." } else { "Перезапускаю." };
        self.link = Link::Failed(format!("{why} {tail}"));
        self.retry_at = Some(Instant::now() + Duration::from_secs(wait));
    }

    fn send(&mut self, line: &str) {
        if let Some(s) = &mut self.stdin
            && writeln!(s, "{line}").and_then(|_| s.flush()).is_err()
        {
            self.stdin = None;
        }
    }

    /// Помощник сам отдаёт вентиляторы BIOS при выходе, поэтому даём ему время закончить.
    fn stop(&mut self) -> bool {
        self.send("quit");
        self.stdin = None;
        if let Some(mut c) = self.child.take() {
            let until = Instant::now() + Duration::from_secs(4);
            while Instant::now() < until {
                match c.try_wait() {
                    Ok(None) => {}
                    Ok(Some(s)) => return s.success(),
                    Err(_) => return false,
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = c.kill();
            let _ = c.wait();
            return false;
        }
        true
    }
}

impl Backend for Sidecar {
    fn poll(&mut self) -> Option<Frame> {
        if let Some(at) = self.retry_at {
            if Instant::now() >= at {
                self.spawn();
            }
            return None;
        }
        self.send("ping");
        let frame = self.rx.as_ref().and_then(|rx| rx.try_iter().last());
        if let Some(f) = frame {
            self.last_frame = Instant::now();
            if let Some(e) = f.error {
                self.fail(format!("Помощник датчиков: {e}."));
                return None;
            }
            self.link = Link::Ok;
            self.failures = 0;
            // Помощник помнит это и после перезапуска самой программы.
            self.lost |= f.lost;
            return Some(f);
        }
        let died = self.child.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None)));
        // Первый опрос дисков и контроллеров бывает долгим.
        let limit = if self.link == Link::Ok { 20 } else { 60 };
        if died {
            self.fail("Помощник датчиков закрылся.".into());
        } else if self.child.is_some() && self.last_frame.elapsed() > Duration::from_secs(limit) {
            self.fail("Помощник датчиков не отвечает.".into());
        }
        None
    }

    fn set(&mut self, id: &str, percent: Option<f32>) {
        match percent {
            Some(p) => {
                // Карту возвращает драйвер, для него прошлое состояние не нужно.
                self.owned |= !id.starts_with("/gpu");
                self.send(&format!("set {id} {p:.1}"));
            }
            None => self.send(&format!("auto {id}")),
        }
    }

    fn laptop(&mut self, w: Wish) {
        self.send(&format!("laptop {} {}", w.mode.map_or("auto", |m| m.code()), w.full as u8));
    }

    fn link(&self) -> Link {
        self.link.clone()
    }

    fn bios_lost(&self) -> bool {
        self.lost
    }

    fn restart(&mut self) {
        let clean = self.stop();
        self.lost |= self.owned && !clean;
        self.owned = false;
        self.failures = 0;
        self.spawn();
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        self.stop();
    }
}

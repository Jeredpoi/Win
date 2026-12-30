//! Подбор DNS: замер серверов настоящими запросами, выбор лучшего, смена с проверкой и возвратом.
use super::Res;
use serde::{Deserialize, Serialize};
use std::hash::{BuildHasher, Hasher};
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Wake = Arc<dyn Fn() + Send + Sync>;

// ---- Известные серверы

pub struct Provider {
    pub name: &'static str,
    pub addrs: [Ipv4Addr; 2],
    pub about: &'static str,
}

const fn ip(a: u8, b: u8, c: u8, d: u8) -> Ipv4Addr {
    Ipv4Addr::new(a, b, c, d)
}
const fn pr(name: &'static str, a: Ipv4Addr, b: Ipv4Addr, about: &'static str) -> Provider {
    Provider { name, addrs: [a, b], about }
}

/// Адреса сверены с официальными страницами: developers.cloudflare.com, developers.google.com, quad9.net,
/// dns.yandex.ru, adguard-dns.io, opendns.com. Comss.one и NextDNS общих адресов для обычного DNS не публикуют.
pub static PROVIDERS: [Provider; 9] = [
    pr("Cloudflare", ip(1, 1, 1, 1), ip(1, 0, 0, 1), "Без фильтров"),
    pr("Cloudflare с защитой", ip(1, 1, 1, 2), ip(1, 0, 0, 2), "Не открывает вредоносные сайты"),
    pr("Google", ip(8, 8, 8, 8), ip(8, 8, 4, 4), "Без фильтров"),
    pr("Quad9", ip(9, 9, 9, 9), ip(149, 112, 112, 112), "Не открывает вредоносные сайты"),
    pr("Яндекс", ip(77, 88, 8, 8), ip(77, 88, 8, 1), "Без фильтров"),
    pr("Яндекс безопасный", ip(77, 88, 8, 88), ip(77, 88, 8, 2), "Не открывает опасные сайты"),
    pr("AdGuard", ip(94, 140, 14, 14), ip(94, 140, 15, 15), "Блокирует рекламу и слежку"),
    pr("AdGuard без фильтров", ip(94, 140, 14, 140), ip(94, 140, 14, 141), "Ничего не блокирует"),
    pr("OpenDNS", ip(208, 67, 222, 222), ip(208, 67, 220, 220), "Не открывает поддельные сайты"),
];

// ---- Запрос и ответ

/// Популярные сайты: ответы на них у сервера почти всегда уже в кэше.
pub const DOMAINS: [&str; 6] = ["google.com", "yandex.ru", "vk.com", "store.steampowered.com", "microsoft.com", "cloudflare.com"];

/// Случайность из стандартной библиотеки: ключи RandomState берутся у системы.
fn random_id() -> u16 {
    std::collections::hash_map::RandomState::new().build_hasher().finish() as u16
}

/// Запрос адреса IPv4 с просьбой разобраться самому серверу.
pub fn query(id: u16, domain: &str) -> Vec<u8> {
    let mut q = id.to_be_bytes().to_vec();
    q.extend([1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for part in domain.split('.') {
        q.push(part.len() as u8);
        q.extend(part.as_bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    q
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reply {
    Good,
    /// Ответ на наш запрос, но сервер не справился. Внутри его код ошибки.
    Bad(u8),
    /// Чужой, опоздавший или битый пакет: ждём дальше.
    Stray,
}

pub fn check(query: &[u8], got: &[u8]) -> Reply {
    let question = &query[12..];
    if got.len() < 12 + question.len()
        || got[..2] != query[..2]
        || got[2] & 0xF8 != 0x80
        || got[4..6] != [0, 1]
        || !got[12..12 + question.len()].eq_ignore_ascii_case(question)
    {
        return Reply::Stray;
    }
    match got[3] & 0x0F {
        // «Такого сайта нет» тоже честный ответ за измеренное время.
        0 | 3 => Reply::Good,
        c => Reply::Bad(c),
    }
}

/// Время ответа, мс. `None`: сервер промолчал или отказал.
pub fn ask(s: &UdpSocket, domain: &str, timeout: Duration) -> Option<f32> {
    let q = query(random_id(), domain);
    let t = Instant::now();
    s.send(&q).ok()?;
    let mut buf = [0u8; 1500];
    loop {
        let left = timeout.checked_sub(t.elapsed()).filter(|d| !d.is_zero())?;
        s.set_read_timeout(Some(left)).ok()?;
        let n = match s.recv(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        match check(&q, &buf[..n]) {
            Reply::Good => return Some(t.elapsed().as_secs_f32() * 1000.0),
            Reply::Bad(_) => return None,
            Reply::Stray => {}
        }
    }
}

/// Сокет, который слышит только этот сервер.
fn dial(a: SocketAddr) -> Option<UdpSocket> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect(a).ok()?;
    Some(s)
}

// ---- Итоги

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub median: f32,
    pub jitter: f32,
    pub loss: f32,
}

/// Медиана, средний скачок между соседними ответами и доля потерянных, %.
pub fn stats(answers: &[Option<f32>]) -> Option<Stats> {
    let got: Vec<f32> = answers.iter().flatten().copied().collect();
    if got.is_empty() {
        return None;
    }
    let mut v = got.clone();
    v.sort_by(f32::total_cmp);
    let n = v.len();
    Some(Stats {
        median: (v[(n - 1) / 2] + v[n / 2]) / 2.0,
        jitter: got.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (n - 1).max(1) as f32,
        loss: 100.0 * (answers.len() - n) as f32 / answers.len() as f32,
    })
}

impl Stats {
    /// Чем меньше, тем лучше. Каждый процент потерь стоит как лишние 2 мс: потерянный запрос ждут секунду.
    pub fn score(&self) -> f32 {
        self.median + self.loss * 2.0
    }
    pub fn fit(&self) -> bool {
        self.loss <= MAX_LOSS
    }
}

const MAX_LOSS: f32 = 20.0;
/// Разницу меньше этой человек не заметит, мс.
const NOTICEABLE: f32 = 3.0;

#[derive(Clone, Debug, Default)]
pub struct Server {
    pub name: String,
    pub addrs: Vec<Ipv4Addr>,
    pub about: String,
    /// Адрес выдаёт роутер: включить значит убрать ручную настройку.
    pub auto: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub server: Server,
    pub answers: Vec<Option<f32>>,
    pub done: bool,
}

impl Row {
    pub fn stats(&self) -> Option<Stats> {
        stats(&self.answers)
    }
}

/// Порядок показа: годные по очкам, потом теряющие запросы, потом ещё не измеренные, последними молчащие.
pub fn order(rows: &[Row]) -> Vec<usize> {
    let key = |r: &Row| match r.stats() {
        Some(s) => (if s.fit() { 0 } else { 1 }, s.score()),
        None => (if r.done { 3 } else { 2 }, 0.0),
    };
    let mut v: Vec<usize> = (0..rows.len()).collect();
    v.sort_by(|a, b| {
        let (a, b) = (key(&rows[*a]), key(&rows[*b]));
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
    });
    v
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// Стоит переключиться на эту строку.
    Switch(usize),
    /// Эта строка быстрее, но разницы не заметить.
    Same(usize),
    /// Уже включён самый быстрый.
    Already(usize),
    Nobody,
}

pub fn verdict(rows: &[Row], current: Option<usize>) -> Verdict {
    let Some(&best) = order(rows).first() else { return Verdict::Nobody };
    let Some(b) = rows[best].stats().filter(Stats::fit) else { return Verdict::Nobody };
    if current == Some(best) {
        return Verdict::Already(best);
    }
    match current.and_then(|i| rows[i].stats()).filter(Stats::fit) {
        Some(c) if c.score() - b.score() < NOTICEABLE => Verdict::Same(best),
        _ => Verdict::Switch(best),
    }
}

// ---- Замер

#[derive(Clone, Copy)]
pub struct Pace {
    pub rounds: usize,
    pub timeout: Duration,
    /// После этого времени новых запросов не начинаем.
    pub limit: Duration,
}

const PACE: Pace = Pace { rounds: 3, timeout: Duration::from_secs(1), limit: Duration::from_millis(6300) };
const STAGGER: Duration = Duration::from_millis(45);

/// Один сервер: круг для разогрева, чтобы ответы попали в кэш, потом круги в зачёт.
pub fn measure(pace: Pace, stop: &AtomicBool, mut ask: impl FnMut(&str) -> Option<f32>, mut on: impl FnMut(Option<f32>)) {
    let t = Instant::now();
    let mut warm = 0;
    for (i, d) in DOMAINS.iter().enumerate() {
        warm += ask(d).is_some() as usize;
        if stop.load(Relaxed) {
            return;
        }
        // Молчит на два запроса подряд: дальше ждать незачем.
        if i == 1 && warm == 0 {
            return on(None);
        }
    }
    for _ in 0..pace.rounds {
        for d in DOMAINS {
            if stop.load(Relaxed) || t.elapsed() > pace.limit {
                return;
            }
            on(ask(d));
        }
    }
}

/// Идущий или законченный замер. Интерфейс каждый кадр забирает строки.
pub struct Bench {
    rows: Arc<Mutex<Vec<Row>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Bench {
    pub fn start(servers: Vec<Server>, demo: bool, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let list = servers.iter().map(|s| s.addrs.first().map(|a| SocketAddr::from((*a, 53)))).collect();
        Self::launch(servers, list, PACE, demo, Arc::new(wake))
    }

    fn launch(servers: Vec<Server>, to: Vec<Option<SocketAddr>>, pace: Pace, demo: bool, wake: Wake) -> Self {
        let rows: Vec<Row> = servers.into_iter().map(|server| Row { server, ..Default::default() }).collect();
        let b = Self { rows: Arc::new(Mutex::new(rows)), stop: Arc::default() };
        for (i, a) in to.into_iter().enumerate() {
            let (rows, stop, wake) = (b.rows.clone(), b.stop.clone(), wake.clone());
            std::thread::spawn(move || {
                std::thread::sleep(STAGGER * i as u32);
                let on = |v| {
                    rows.lock().unwrap().get_mut(i).unwrap().answers.push(v);
                    wake();
                };
                if demo {
                    measure(pace, &stop, demo_ask(i), on);
                } else if let Some(s) = a.and_then(dial) {
                    measure(pace, &stop, |d| ask(&s, d, pace.timeout), on);
                }
                rows.lock().unwrap()[i].done = true;
                wake();
            });
        }
        b
    }

    pub fn rows(&self) -> Vec<Row> {
        self.rows.lock().unwrap().clone()
    }
}

/// Правдоподобные ответы для демо, без сети.
fn demo_ask(i: usize) -> impl FnMut(&str) -> Option<f32> {
    // Первым в списке стоит сервер провайдера.
    const BASE: [f32; 10] = [31.0, 13.4, 14.2, 19.8, 27.5, 8.6, 9.9, 42.0, 44.5, 0.0];
    let base = BASE[i % BASE.len()];
    let mut n = 0u32;
    move |_| {
        n += 1;
        std::thread::sleep(Duration::from_millis(if base == 0.0 { 900 } else { 80 + base as u64 * 3 }));
        let lost = base == 0.0 || (base == 44.5 && n % 4 == 0);
        (!lost).then(|| base + noise(n + i as u32 * 31) * base * 0.2)
    }
}

/// Ровный псевдошум от -1 до 1.
pub(super) fn noise(n: u32) -> f32 {
    ((n as f32 * 12.9898).sin() * 43758.547).fract()
}

// ---- Что включено сейчас

/// Ручная настройка DNS одной сетевой карты. Пустые списки значат «автоматически».
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub guid: String,
    pub servers: Vec<Ipv4Addr>,
    /// Windows 11 хранит DNS, заданный для одной сети, отдельно, и он важнее общего.
    #[serde(default)]
    pub profile: Vec<Ipv4Addr>,
}

#[derive(Clone, Debug, Default)]
pub struct Adapter {
    pub set: Saved,
    pub dhcp: Vec<Ipv4Addr>,
    /// Через эту карту идёт интернет.
    pub main: bool,
    /// Интернет есть, но идёт мимо физических карт: через VPN.
    pub vpn: bool,
    /// Роутер выдал ещё и DNS по IPv6, а мы меняем только IPv4.
    pub v6: bool,
}

impl Adapter {
    /// Серверы, к которым Windows обращается на деле.
    pub fn servers(&self) -> &[Ipv4Addr] {
        [&self.set.profile, &self.set.servers, &self.dhcp].into_iter().find(|v| !v.is_empty()).map_or(&[], |v| v)
    }
    pub fn auto(&self) -> bool {
        self.set.profile.is_empty() && self.set.servers.is_empty()
    }
}

/// Список из реестра: адреса через запятую или пробел.
pub fn parse_list(s: &str) -> Vec<Ipv4Addr> {
    s.split([',', ' ', ';']).filter_map(|x| x.trim().parse().ok()).filter(|a: &Ipv4Addr| !a.is_unspecified()).collect()
}
pub fn join(v: &[Ipv4Addr], by: &str) -> String {
    v.iter().map(Ipv4Addr::to_string).collect::<Vec<_>>().join(by)
}

#[derive(Clone, Default)]
pub struct Now {
    pub adapter: Option<Adapter>,
    /// Что было до первой смены. Пусто: через «Тягу» DNS не меняли.
    pub backup: Vec<Saved>,
}

pub fn now(net: &dyn Net) -> Now {
    let mut a = net.adapters();
    a.sort_by_key(|a| !a.main);
    Now { adapter: a.into_iter().next(), backup: net.load() }
}

impl Now {
    /// Почему после смены сайты всё равно могут спрашивать другой сервер.
    pub fn caveat(&self) -> Option<&'static str> {
        let a = self.adapter.as_ref()?;
        if a.vpn {
            Some("Сейчас интернет идёт через VPN, а у него свой DNS. Выбор ниже заработает, когда VPN выключен.")
        } else if a.v6 {
            Some("Роутер выдаёт ещё и DNS по IPv6, а здесь меняется обычный, для IPv4. Часть запросов Windows может отправлять по-старому.")
        } else {
            None
        }
    }
    /// Кого измерять: нынешний сервер, автоматический, если он другой, и все известные.
    pub fn servers(&self) -> Vec<Server> {
        let known = |v: &[Ipv4Addr]| v.first().is_none_or(|a| PROVIDERS.iter().any(|p| p.addrs.contains(a)));
        let mut out = vec![];
        if let Some(a) = &self.adapter {
            if !a.auto() && !known(a.servers()) {
                out.push(Server { name: "Заданный вручную".into(), addrs: a.servers().to_vec(), about: "Адрес из настроек Windows".into(), auto: false });
            }
            if !known(&a.dhcp) && (a.auto() || a.servers().first() != a.dhcp.first()) {
                out.push(Server { name: "Автоматический".into(), addrs: a.dhcp.clone(), about: "Адрес выдаёт роутер".into(), auto: true });
            }
        }
        out.extend(PROVIDERS.iter().map(|p| Server { name: p.name.into(), addrs: p.addrs.to_vec(), about: p.about.into(), auto: false }));
        out
    }
    pub fn is(&self, s: &Server) -> bool {
        self.adapter.as_ref().and_then(|a| a.servers().first()).is_some_and(|a| s.addrs.contains(a))
    }
}

// ---- Смена

/// Доступ к настройкам: настоящий, демонстрационный и поддельный для тестов.
pub trait Net: Send + Sync {
    /// Подключённые карты, которым можно менять DNS.
    fn adapters(&self) -> Vec<Adapter>;
    fn write(&self, s: &Saved) -> Res<()>;
    /// Сервер отвечает на прямой запрос.
    fn answers(&self, a: Ipv4Addr) -> bool;
    /// Сама Windows находит сайты с нынешними настройками.
    fn resolves(&self) -> bool;
    fn load(&self) -> Vec<Saved>;
    /// Пустой список удаляет файл.
    fn save(&self, v: &[Saved]) -> Res<()>;
}

fn write_all(net: &dyn Net, list: &[Saved]) -> Res<()> {
    // Одна упрямая карта не должна помешать остальным.
    list.iter().map(|s| net.write(s)).fold(Ok(()), |a, b| a.and(b))
}

/// Включает серверы на всех подключённых картах, пустой список значит «автоматически».
/// Если после смены сайты не находятся, возвращает всё назад.
pub fn switch(net: &dyn Net, to: &[Ipv4Addr]) -> Res<()> {
    let was: Vec<Saved> = net.adapters().into_iter().map(|a| a.set).collect();
    if was.is_empty() {
        return Err("Подключённых сетевых карт нет".into());
    }
    if !to.is_empty() && !to.iter().any(|a| net.answers(*a)) {
        return Err("Этот сервер сейчас не отвечает, поэтому DNS не менял".into());
    }
    let old = net.load();
    let mut keep = old.clone();
    keep.extend(was.iter().filter(|s| old.iter().all(|o| o.guid != s.guid)).cloned());
    net.save(&keep).map_err(|e| format!("Не удалось запомнить прежний DNS, поэтому не менял его: {e}"))?;

    let want: Vec<Saved> = was.iter().map(|s| Saved { guid: s.guid.clone(), servers: to.to_vec(), profile: vec![] }).collect();
    let why = match write_all(net, &want) {
        Err(e) => format!("Windows не сменила DNS: {e}"),
        Ok(()) if !net.resolves() => "С этим DNS сайты не открываются".into(),
        Ok(()) => return Ok(()),
    };
    match write_all(net, &was) {
        Ok(()) => {
            let _ = net.save(&old);
            Err(format!("{why}. Вернул прежние настройки"))
        }
        Err(e) => Err(format!("{why}. Прежние настройки вернуть не вышло: {e}. Нажмите «Вернуть как было»")),
    }
}

/// Возвращает то, что было до первой смены. Что не вышло, остаётся в файле.
pub fn restore(net: &dyn Net) -> Res<()> {
    let mut err = Ok(());
    let mut left = net.load();
    left.retain(|s| match net.write(s) {
        Ok(()) => false,
        Err(e) => {
            err = Err(format!("Windows не вернула прежний DNS: {e}"));
            true
        }
    });
    net.save(&left)?;
    err
}

#[cfg(windows)]
pub struct Real;

#[cfg(windows)]
impl Real {
    fn file() -> std::path::PathBuf {
        crate::config::Config::dir().join("dns_backup.json")
    }
}

#[cfg(windows)]
impl Net for Real {
    fn adapters(&self) -> Vec<Adapter> {
        super::dns_adapters()
    }
    fn write(&self, s: &Saved) -> Res<()> {
        super::write_dns(s)
    }
    fn answers(&self, a: Ipv4Addr) -> bool {
        dial((a, 53).into()).is_some_and(|s| DOMAINS.iter().take(3).any(|d| ask(&s, d, PACE.timeout).is_some()))
    }
    fn resolves(&self) -> bool {
        use std::net::ToSocketAddrs;
        let _ = super::flush_dns();
        DOMAINS.iter().take(3).any(|d| (*d, 443).to_socket_addrs().is_ok_and(|mut a| a.next().is_some()))
    }
    fn load(&self) -> Vec<Saved> {
        std::fs::read(Self::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self, v: &[Saved]) -> Res<()> {
        let f = Self::file();
        let r = if v.is_empty() {
            match std::fs::remove_file(&f) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                r => r,
            }
        } else {
            let tmp = f.with_extension("tmp");
            std::fs::create_dir_all(crate::config::Config::dir())
                .and_then(|_| {
                    use std::io::Write;
                    // Прежний DNS должен пережить и выключение света посреди смены.
                    let mut f = std::fs::File::create(&tmp)?;
                    f.write_all(&serde_json::to_vec_pretty(v)?)?;
                    f.sync_all()
                })
                .and_then(|_| std::fs::rename(&tmp, &f))
        };
        r.map_err(|e| e.to_string())
    }
}

/// Система понарошку: переключения видны, но живут только в памяти.
pub struct Demo(Mutex<(Adapter, Vec<Saved>)>);

impl Default for Demo {
    fn default() -> Self {
        let set = Saved { guid: "demo".into(), ..Default::default() };
        Self(Mutex::new((Adapter { set, dhcp: vec![ip(192, 168, 1, 1)], main: true, ..Default::default() }, vec![])))
    }
}

impl Net for Demo {
    fn adapters(&self) -> Vec<Adapter> {
        vec![self.0.lock().unwrap().0.clone()]
    }
    fn write(&self, s: &Saved) -> Res<()> {
        self.0.lock().unwrap().0.set = s.clone();
        Ok(())
    }
    fn answers(&self, a: Ipv4Addr) -> bool {
        std::thread::sleep(Duration::from_millis(500));
        // Последний в списке в демо молчит.
        !PROVIDERS[8].addrs.contains(&a)
    }
    fn resolves(&self) -> bool {
        true
    }
    fn load(&self) -> Vec<Saved> {
        self.0.lock().unwrap().1.clone()
    }
    fn save(&self, v: &[Saved]) -> Res<()> {
        self.0.lock().unwrap().1 = v.to_vec();
        Ok(())
    }
}

pub fn net(demo: bool) -> Arc<dyn Net> {
    #[cfg(windows)]
    if !demo {
        return Arc::new(Real);
    }
    let _ = demo;
    Arc::new(Demo::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(q: &[u8], rcode: u8) -> Vec<u8> {
        let mut r = q.to_vec();
        (r[2], r[3], r[7]) = (0x81, 0x80 | rcode, 1);
        r.extend([0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4]);
        r
    }

    #[test]
    fn query_bytes() {
        let q = query(0xABCD, "ya.ru");
        assert_eq!(q, b"\xAB\xCD\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x02ya\x02ru\x00\x00\x01\x00\x01");
    }

    #[test]
    fn replies() {
        let q = query(7, "google.com");
        assert_eq!(check(&q, &reply(&q, 0)), Reply::Good);
        assert_eq!(check(&q, &reply(&q, 3)), Reply::Good);
        assert_eq!(check(&q, &reply(&q, 2)), Reply::Bad(2));
        let r = reply(&q, 0);
        for n in 0..q.len() {
            assert_eq!(check(&q, &r[..n]), Reply::Stray, "обрезан до {n}");
        }
        assert_eq!(check(&q, &reply(&query(8, "google.com"), 0)), Reply::Stray, "чужой номер");
        assert_eq!(check(&q, &reply(&query(7, "yandex.com"), 0)), Reply::Stray, "чужой вопрос");
        assert_eq!(check(&q, &q), Reply::Stray, "это запрос, а не ответ");
    }

    #[test]
    fn numbers() {
        let s = stats(&[Some(10.0), None, Some(14.0), Some(12.0)]).unwrap();
        assert_eq!((s.median, s.jitter, s.loss), (12.0, 3.0, 25.0));
        assert_eq!(stats(&[Some(10.0), Some(20.0)]).unwrap().median, 15.0);
        assert_eq!(stats(&[None, None]), None);
        assert_eq!(stats(&[]), None);
    }

    fn row(ms: f32, lost: usize) -> Row {
        let mut answers = vec![Some(ms); 20 - lost];
        answers.extend(vec![None; lost]);
        Row { answers, done: true, ..Default::default() }
    }

    #[test]
    fn ranking() {
        // Быстрый, но теряет четверть; чуть теряет; надёжный; молчит; ещё не измерен.
        let mut rows = vec![row(5.0, 5), row(10.0, 1), row(15.0, 0), row(0.0, 20), Row::default()];
        assert_eq!(order(&rows), [2, 1, 0, 4, 3]);
        assert_eq!(verdict(&rows, Some(2)), Verdict::Already(2));
        assert_eq!(verdict(&rows, None), Verdict::Switch(2));
        assert_eq!(verdict(&rows, Some(3)), Verdict::Switch(2), "нынешний молчит");
        rows[2] = row(17.5, 0);
        assert_eq!(verdict(&[row(17.5, 0), row(15.0, 0)], Some(0)), Verdict::Same(1), "2,5 мс не заметить");
        assert_eq!(verdict(&[row(18.0, 0), row(15.0, 0)], Some(0)), Verdict::Switch(1));
        assert_eq!(verdict(&[row(5.0, 5)], None), Verdict::Nobody, "много потерь");
        assert_eq!(verdict(&[], None), Verdict::Nobody);
    }

    /// Местный сервер: ждёт `delay` и молчит на каждый `drop`-й запрос, перед ответом шлёт мусор.
    fn fake(delay: u64, drop: usize) -> SocketAddr {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let a = s.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            let mut n = 0;
            while let Ok((len, from)) = s.recv_from(&mut buf) {
                n += 1;
                if drop > 0 && n % drop == 0 {
                    continue;
                }
                std::thread::sleep(Duration::from_millis(delay));
                let q = &buf[..len];
                let mut wrong = reply(q, 0);
                wrong[0] ^= 0xFF;
                for r in [wrong, vec![1, 2, 3], reply(q, 0)] {
                    let _ = s.send_to(&r, from);
                }
            }
        });
        a
    }

    #[test]
    fn bench_against_local_servers() {
        let to = [fake(25, 0), fake(3, 0), fake(1, 2), fake(0, 1)];
        let pace = Pace { rounds: 2, timeout: Duration::from_millis(150), limit: Duration::from_secs(5) };
        let b = Bench::launch(vec![Server::default(); 4], to.map(Some).to_vec(), pace, false, Arc::new(|| {}));
        let t = Instant::now();
        while !b.rows().iter().all(|r| r.done) {
            assert!(t.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(10));
        }
        let rows = b.rows();
        let s = rows[0].stats().unwrap();
        assert!(s.median >= 25.0 && s.loss == 0.0, "{s:?}");
        assert_eq!(rows[0].answers.len(), 12, "разогрев не считается");
        assert_eq!(rows[2].stats().unwrap().loss, 50.0);
        assert_eq!(rows[3].stats(), None);
        assert_eq!(order(&rows), [1, 0, 2, 3]);
        assert_eq!(verdict(&rows, Some(0)), Verdict::Switch(1));
    }

    #[test]
    fn bench_respects_limit() {
        let pace = Pace { limit: Duration::from_millis(60), ..PACE };
        let (stop, mut n) = (AtomicBool::new(false), 0);
        measure(pace, &stop, |_| { std::thread::sleep(Duration::from_millis(15)); Some(1.0) }, |_| n += 1);
        assert_eq!(n, 0);
    }

    #[derive(Default)]
    struct Fake {
        cards: Mutex<Vec<Adapter>>,
        file: Mutex<Vec<Saved>>,
        dead: bool,
        broken: bool,
        no_disk: bool,
    }
    impl Net for Fake {
        fn adapters(&self) -> Vec<Adapter> {
            self.cards.lock().unwrap().clone()
        }
        fn write(&self, s: &Saved) -> Res<()> {
            self.cards.lock().unwrap().iter_mut().filter(|c| c.set.guid == s.guid).for_each(|c| c.set = s.clone());
            Ok(())
        }
        fn answers(&self, _: Ipv4Addr) -> bool {
            !self.dead
        }
        fn resolves(&self) -> bool {
            !self.broken
        }
        fn load(&self) -> Vec<Saved> {
            self.file.lock().unwrap().clone()
        }
        fn save(&self, v: &[Saved]) -> Res<()> {
            if self.no_disk {
                return Err("диск".into());
            }
            *self.file.lock().unwrap() = v.to_vec();
            Ok(())
        }
    }
    fn cards() -> Mutex<Vec<Adapter>> {
        let s = |g: &str, a: &str, p: &str| Saved { guid: g.into(), servers: parse_list(a), profile: parse_list(p) };
        let a = |set| Adapter { set, ..Default::default() };
        Mutex::new(vec![a(s("a", "10.0.0.1,10.0.0.2", "10.0.0.3")), a(s("b", "", ""))])
    }
    fn sets(f: &Fake) -> Vec<Saved> {
        f.adapters().into_iter().map(|a| a.set).collect()
    }

    #[test]
    fn switch_twice_and_restore() {
        let f = Fake { cards: cards(), ..Default::default() };
        let was = sets(&f);
        switch(&f, &PROVIDERS[0].addrs).unwrap();
        switch(&f, &PROVIDERS[2].addrs).unwrap();
        assert!(sets(&f).iter().all(|s| s.servers == PROVIDERS[2].addrs && s.profile.is_empty()));
        assert_eq!(f.load(), was, "помним самое первое");
        restore(&f).unwrap();
        assert_eq!(sets(&f), was);
        assert!(f.load().is_empty());
    }

    #[test]
    fn failed_switch_changes_nothing() {
        for f in [
            Fake { cards: cards(), dead: true, ..Default::default() },
            Fake { cards: cards(), broken: true, ..Default::default() },
            Fake { cards: cards(), no_disk: true, ..Default::default() },
        ] {
            let was = sets(&f);
            assert!(switch(&f, &PROVIDERS[0].addrs).is_err());
            assert_eq!(sets(&f), was);
            assert!(f.load().is_empty());
        }
    }

    #[test]
    fn vpn_and_ipv6_are_admitted() {
        let n = |vpn, v6| Now { adapter: Some(Adapter { vpn, v6, ..Default::default() }), backup: vec![] };
        assert!(n(true, true).caveat().unwrap().contains("VPN"));
        assert!(n(false, true).caveat().unwrap().contains("IPv6"));
        assert_eq!(n(false, false).caveat(), None);
    }

    #[test]
    fn who_is_current() {
        let a = Adapter { dhcp: parse_list("192.168.0.1 8.8.8.8"), ..Default::default() };
        let mut n = Now { adapter: Some(a), backup: vec![] };
        let list = n.servers();
        assert!(list[0].auto && n.is(&list[0]) && list.len() == PROVIDERS.len() + 1);
        n.adapter.as_mut().unwrap().set.servers = parse_list("1.1.1.1");
        let list = n.servers();
        assert!(list[0].auto && !n.is(&list[0]) && n.is(&list[1]), "автоматический остаётся в списке");
        n.adapter.as_mut().unwrap().set.profile = parse_list("5.5.5.5");
        assert_eq!(n.servers()[0].addrs, parse_list("5.5.5.5"));
        assert_eq!(parse_list("0.0.0.0, x'; rm, 9.9.9.9"), parse_list("9.9.9.9"));
    }
}

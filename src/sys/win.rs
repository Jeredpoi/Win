use super::*;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{AF_INET6, SOCKADDR_IN6};
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::System::RemoteDesktop::*;
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::Shutdown::LockWorkStation;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE, DRIVE_REMOVABLE};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowThreadProcessId, HWND_BROADCAST, IsIconic, SMTO_ABORTIFHUNG, SPI_SETMOUSE, SendMessageTimeoutW, SystemParametersInfoW, WM_SETTINGCHANGE,
};
use windows_sys::core::GUID;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

const NO_WINDOW: u32 = 0x0800_0000;

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
}
unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}
pub(super) fn last_error() -> String {
    std::io::Error::last_os_error().to_string()
}

/// Программа из System32 по полному пути: мы работаем от администратора, искать по PATH нельзя.
pub(super) fn system(exe: &str) -> Command {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or(r"C:\Windows".into());
    let mut c = Command::new(root.join("System32").join(exe));
    c.creation_flags(NO_WINDOW);
    c
}
pub(super) fn run(c: &mut Command) -> Res<()> {
    match c.output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("Windows отказала, код {}", o.status.code().unwrap_or(-1))),
        Err(e) => Err(e.to_string()),
    }
}

// ---- Питание

pub(super) fn guid_text(g: &GUID) -> String {
    let d = g.data4;
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

pub(super) fn plan_guids() -> Vec<GUID> {
    let mut out = vec![];
    for i in 0..64 {
        let mut g = GUID::from_u128(0);
        let mut size = size_of::<GUID>() as u32;
        let r = unsafe { PowerEnumerate(null_mut(), null(), null(), ACCESS_SCHEME, i, (&raw mut g).cast(), &mut size) };
        if r != ERROR_SUCCESS {
            break;
        }
        out.push(g);
    }
    out
}

pub fn plans() -> Vec<Plan> {
    let mut active = String::new();
    unsafe {
        let mut p: *mut GUID = null_mut();
        if PowerGetActiveScheme(null_mut(), &mut p) == ERROR_SUCCESS && !p.is_null() {
            active = guid_text(&*p);
            LocalFree(p.cast());
        }
    }
    plan_guids()
        .iter()
        .map(|g| {
            let mut buf = [0u16; 256];
            let mut size = size_of_val(&buf) as u32;
            let r = unsafe { PowerReadFriendlyName(null_mut(), g, null(), null(), buf.as_mut_ptr().cast(), &mut size) };
            buf[255] = 0;
            let guid = guid_text(g);
            let name = if r == ERROR_SUCCESS { unsafe { from_wide(buf.as_ptr()) } } else { guid.clone() };
            Plan { active: guid == active, name, guid }
        })
        .collect()
}

pub fn set_plan(guid: &str) -> Res<()> {
    let g = plan_guids().into_iter().find(|g| guid_text(g) == guid).ok_or("Такого плана питания больше нет")?;
    match unsafe { PowerSetActiveScheme(null_mut(), &g) } {
        ERROR_SUCCESS => Ok(()),
        e => Err(std::io::Error::from_raw_os_error(e as i32).to_string()),
    }
}

pub fn power(a: PowerAction, seconds: u32) -> Res<()> {
    let t = seconds.to_string();
    let plan = |how: &str| match system("shutdown.exe").args([how, "/t", &t]).output() {
        Ok(o) if o.status.code() == Some(1190) => Err("Выключение уже назначено. Сначала отмените таймер".into()),
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("Windows отказала, код {}", o.status.code().unwrap_or(-1))),
        Err(e) => Err(e.to_string()),
    };
    match a {
        PowerAction::Lock => (unsafe { LockWorkStation() } != 0).then_some(()).ok_or_else(last_error),
        PowerAction::Sleep => {
            std::thread::spawn(|| unsafe { SetSuspendState(false, false, false) });
            Ok(())
        }
        PowerAction::Restart => plan("/r"),
        PowerAction::Shutdown => plan("/s"),
    }
}
pub fn cancel_power() -> Res<()> {
    match system("shutdown.exe").arg("/a").output() {
        Ok(o) if o.status.code() == Some(1116) => Err("Таймер не стоит, отменять нечего".into()),
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!("Windows отказала, код {}", o.status.code().unwrap_or(-1))),
        Err(e) => Err(e.to_string()),
    }
}

// ---- Автозапуск программ

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

fn hive(all: bool) -> RegKey {
    RegKey::predef(if all { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER })
}
fn approved(all: bool, sub: &str, name: &str) -> bool {
    // Чётный первый байт значит «включено», записи нет тоже «включено».
    hive(all)
        .open_subkey(format!(r"{APPROVED}\{sub}"))
        .and_then(|k| k.get_raw_value(name))
        .map_or(true, |v| v.bytes.first().is_none_or(|b| b % 2 == 0))
}

pub fn startup() -> Vec<Startup> {
    let mut out = vec![];
    for (all, path, sub) in [(false, RUN, "Run"), (true, RUN, "Run"), (true, RUN32, "Run32")] {
        let Ok(k) = hive(all).open_subkey(path) else { continue };
        for (name, _) in k.enum_values().flatten() {
            let command: String = k.get_value(&name).unwrap_or_default();
            if command.is_empty() {
                continue;
            }
            out.push(Startup { enabled: approved(all, sub, &name), name, command, all_users: all, approved: sub.into() });
        }
    }
    for (all, var) in [(false, "APPDATA"), (true, "ProgramData")] {
        let Some(base) = std::env::var_os(var) else { continue };
        let dir = PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            out.push(Startup {
                enabled: approved(all, "StartupFolder", &name),
                command: e.path().display().to_string(),
                name,
                all_users: all,
                approved: "StartupFolder".into(),
            });
        }
    }
    out.sort_by_key(|s| s.name.to_lowercase());
    out
}

pub fn set_startup(s: &Startup, on: bool) -> Res<()> {
    let (k, _) = hive(s.all_users).create_subkey(format!(r"{APPROVED}\{}", s.approved)).map_err(|e| e.to_string())?;
    let mut bytes = vec![0u8; 12];
    bytes[0] = if on { 2 } else { 3 };
    k.set_raw_value(&s.name, &RegValue { bytes: bytes.into(), vtype: REG_BINARY }).map_err(|e| e.to_string())
}

// ---- Службы

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}
fn scm(access: u32) -> Res<Handle> {
    let h = unsafe { OpenSCManagerW(null(), null(), access) };
    if h.is_null() { Err(last_error()) } else { Ok(Handle(h)) }
}
fn open_service(m: &Handle, name: &str, access: u32) -> Res<Handle> {
    let h = unsafe { OpenServiceW(m.0, wide(name).as_ptr(), access) };
    if h.is_null() { Err(last_error()) } else { Ok(Handle(h)) }
}

pub fn services() -> Res<Vec<Service>> {
    let m = scm(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let (mut need, mut count) = (0u32, 0u32);
    // u64 ради выравнивания структур.
    let mut buf: Vec<u64> = vec![];
    loop {
        let (bytes, mut resume) = ((buf.len() * 8) as u32, 0u32);
        let ok = unsafe {
            EnumServicesStatusExW(
                m.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, buf.as_mut_ptr().cast(), bytes, &mut need, &mut count,
                &mut resume, null(),
            )
        };
        if ok != 0 {
            break;
        }
        if unsafe { GetLastError() } != ERROR_MORE_DATA {
            return Err(last_error());
        }
        buf = vec![0; (bytes + need) as usize / 8 + 512];
    }
    let list = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize) };
    let windir = std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into()).to_lowercase();
    let mut out = vec![];
    for s in list {
        let (name, title) = unsafe { (from_wide(s.lpServiceName), from_wide(s.lpDisplayName)) };
        let Ok(h) = open_service(&m, &name, SERVICE_QUERY_CONFIG) else { continue };
        let mut cfg = [0u64; 1024];
        let mut need = 0;
        if unsafe { QueryServiceConfigW(h.0, cfg.as_mut_ptr().cast(), 8192, &mut need) } == 0 {
            continue;
        }
        let cfg = unsafe { &*cfg.as_ptr().cast::<QUERY_SERVICE_CONFIGW>() };
        let path = unsafe { from_wide(cfg.lpBinaryPathName) }.to_lowercase().replace('"', "");
        out.push(Service {
            running: s.ServiceStatusProcess.dwCurrentState == SERVICE_RUNNING,
            start: match cfg.dwStartType {
                SERVICE_AUTO_START => Start::Auto,
                SERVICE_DISABLED => Start::Disabled,
                _ => Start::Manual,
            },
            microsoft: path.starts_with(&windir) && !path.contains("driverstore"),
            name,
            title,
        });
    }
    out.sort_by_key(|s| s.title.to_lowercase());
    Ok(out)
}

pub fn run_service(name: &str, on: bool) -> Res<()> {
    if !on && service_is_vital(name) {
        return Err("Эта служба нужна самой Windows".into());
    }
    let h = open_service(&scm(SC_MANAGER_CONNECT)?, name, SERVICE_QUERY_STATUS | if on { SERVICE_START } else { SERVICE_STOP })?;
    let mut st = SERVICE_STATUS::default();
    let ok = unsafe { if on { StartServiceW(h.0, 0, null()) } else { ControlService(h.0, SERVICE_CONTROL_STOP, &mut st) } };
    if ok == 0 {
        return Err(last_error());
    }
    // Ждём, пока служба сменит состояние, иначе список покажет старое.
    let want = if on { SERVICE_RUNNING } else { SERVICE_STOPPED };
    for _ in 0..50 {
        if unsafe { QueryServiceStatus(h.0, &mut st) } == 0 || st.dwCurrentState == want {
            return Ok(());
        }
        if on && st.dwCurrentState == SERVICE_STOPPED {
            return Err("Служба запустилась и сразу остановилась".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Err("Служба не ответила за 10 секунд".into())
}

pub fn set_service_start(name: &str, start: Start) -> Res<()> {
    if service_is_vital(name) {
        return Err("Эта служба нужна самой Windows".into());
    }
    let h = open_service(&scm(SC_MANAGER_CONNECT)?, name, SERVICE_CHANGE_CONFIG)?;
    let t = match start {
        Start::Auto => SERVICE_AUTO_START,
        Start::Manual => SERVICE_DEMAND_START,
        Start::Disabled => SERVICE_DISABLED,
    };
    let ok = unsafe {
        ChangeServiceConfigW(h.0, SERVICE_NO_CHANGE, t, SERVICE_NO_CHANGE, null(), null(), null_mut(), null(), null(), null(), null())
    };
    (ok != 0).then_some(()).ok_or_else(last_error)
}

// ---- Программы

pub fn programs() -> Vec<Program> {
    const P: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    const P32: &str = r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out: Vec<Program> = vec![];
    for (all, path) in [(false, P), (true, P), (true, P32)] {
        let Ok(root) = hive(all).open_subkey(path) else { continue };
        for key in root.enum_keys().flatten() {
            let Ok(k) = root.open_subkey(&key) else { continue };
            let s = |n: &str| k.get_value::<String, _>(n).unwrap_or_default();
            let d = |n: &str| k.get_value::<u32, _>(n).unwrap_or(0);
            let (name, uninstall) = (s("DisplayName"), s("UninstallString"));
            if name.is_empty() || uninstall.is_empty() || d("SystemComponent") == 1 || d("NoRemove") == 1 || !s("ParentKeyName").is_empty() {
                continue;
            }
            // Для MSI в реестре часто записан /I, то есть «изменить», а не «удалить».
            let uninstall = if d("WindowsInstaller") == 1 && key.starts_with('{') { format!("msiexec.exe /X{key}") } else { uninstall };
            if out.iter().any(|p| p.name == name && p.version == s("DisplayVersion")) {
                continue;
            }
            out.push(Program { publisher: s("Publisher"), version: s("DisplayVersion"), bytes: d("EstimatedSize") as u64 * 1024, name, uninstall });
        }
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

/// Без cmd: он спотыкается о пробелы в пути без кавычек, а ошибку в скрытом окне никто не увидит.
pub fn uninstall(p: &Program) -> Res<()> {
    let line = expand(&p.uninstall);
    let (exe, args) = split_command(&line, |s| std::path::Path::new(s).is_file());
    let mut c = if exe.contains(['\\', '/']) {
        Command::new(&exe)
    } else {
        system(if exe.contains('.') { exe.clone() } else { format!("{exe}.exe") }.as_str())
    };
    if let Some(d) = std::path::Path::new(&exe).parent().filter(|d| d.is_dir()) {
        c.current_dir(d);
    }
    c.raw_arg(args).spawn().map(|_| ()).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("Установщик этой программы пропал: {exe}"),
        _ => format!("Установщик не запустился: {e}"),
    })
}

/// Подставляет %ProgramFiles% и подобное.
fn expand(s: &str) -> String {
    let (s, mut out) = (wide(s), vec![0u16; 32768]);
    let n = unsafe { ExpandEnvironmentStringsW(s.as_ptr(), out.as_mut_ptr(), out.len() as u32) };
    if n == 0 { from_slice(&s) } else { from_slice(&out) }
}
fn from_slice(s: &[u16]) -> String {
    String::from_utf16_lossy(s.split(|c| *c == 0).next().unwrap_or_default())
}

// ---- Процессы

pub fn set_priority(pid: u32, p: Priority) -> Res<()> {
    let class = match p {
        Priority::Low => BELOW_NORMAL_PRIORITY_CLASS,
        Priority::Normal => NORMAL_PRIORITY_CLASS,
        Priority::High => HIGH_PRIORITY_CLASS,
    };
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
        if h.is_null() {
            return Err(last_error());
        }
        let ok = SetPriorityClass(h, class);
        let res = (ok != 0).then_some(()).ok_or_else(last_error);
        CloseHandle(h);
        res
    }
}

/// Завершает процесс, если без него Windows проживёт.
pub fn kill(pid: u32) -> Res<()> {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return Err(last_error());
        }
        let mut critical = 0;
        let res = if IsProcessCritical(h, &mut critical) != 0 && critical != 0 {
            Err("без него Windows упадёт в синий экран".into())
        } else {
            (TerminateProcess(h, 1) != 0).then_some(()).ok_or_else(last_error)
        };
        CloseHandle(h);
        res
    }
}

// ---- Сеть

const TCPIP: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";

/// `{xxxxxxxx-xxxx-…}` из реестра в GUID. Всё лишнее не проходит.
fn parse_guid(s: &str) -> Option<GUID> {
    let hex: String = s.strip_prefix('{')?.strip_suffix('}')?.split('-').collect();
    (hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| GUID::from_u128(u128::from_str_radix(&hex, 16).unwrap()))
}

/// Адрес, с которого Windows выходит в интернет. Соединение UDP ничего не отправляет.
fn route_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("1.1.1.1:53").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

/// Подключённые физические карты с адресом и их DNS. Мост Hyper-V считаем, если интернет идёт через него.
pub fn dns_adapters() -> Vec<dns::Adapter> {
    let Ok(root) = hive(true).open_subkey(TCPIP) else { return vec![] };
    let route = route_ip();
    let v6 = ipv6_dns();
    let mut out: Vec<dns::Adapter> = vec![];
    for guid in root.enum_keys().flatten() {
        let (Some(g), Ok(k)) = (parse_guid(&guid), root.open_subkey(&guid)) else { continue };
        let s = |n: &str| k.get_value::<String, _>(n).unwrap_or_default();
        let mut ips = k.get_value::<Vec<String>, _>("IPAddress").unwrap_or_default();
        ips.push(s("DhcpIPAddress"));
        ips.retain(|a| !a.is_empty() && a != "0.0.0.0");
        if ips.is_empty() {
            continue;
        }
        let main = route.as_ref().is_some_and(|r| ips.contains(r));
        let mut row = MIB_IF_ROW2::default();
        // Адрес в реестре остаётся и у отключённой карты, поэтому спрашиваем, работает ли она.
        let ok = unsafe { ConvertInterfaceGuidToLuid(&g, &mut row.InterfaceLuid) == ERROR_SUCCESS && GetIfEntry2(&mut row) == ERROR_SUCCESS };
        let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
        let bridge = main && String::from_utf16_lossy(&row.Description).starts_with("Hyper-V");
        if !ok || row.OperStatus != IfOperStatusUp || !(hardware || bridge) {
            continue;
        }
        let list = |n: &str| dns::parse_list(&s(n));
        let v6 = v6.iter().any(|g| g.eq_ignore_ascii_case(&guid));
        let set = dns::Saved { servers: list("NameServer"), profile: list("ProfileNameServer"), guid };
        out.push(dns::Adapter { set, dhcp: list("DhcpNameServer"), main, vpn: false, v6 });
    }
    let vpn = route.is_some() && out.iter().all(|a| !a.main);
    out.iter_mut().for_each(|a| a.vpn = vpn);
    out
}

/// Номера карт, которым выдан DNS по IPv6. Заглушки fec0:: Windows подставляет сама, они не в счёт.
fn ipv6_dns() -> Vec<String> {
    let flags = GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_FRIENDLY_NAME;
    // u64 ради выравнивания структур.
    let mut buf = vec![0u64; 4096];
    let mut out = vec![];
    unsafe {
        for _ in 0..3 {
            let mut n = (buf.len() * 8) as u32;
            match GetAdaptersAddresses(AF_INET6 as u32, flags, null(), buf.as_mut_ptr().cast(), &mut n) {
                ERROR_SUCCESS => break,
                ERROR_BUFFER_OVERFLOW => buf = vec![0; n as usize / 8 + 512],
                _ => return out,
            }
        }
        let mut a = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !a.is_null() {
            let mut d = (*a).FirstDnsServerAddress;
            while !d.is_null() {
                let s = (*d).Address.lpSockaddr;
                if !s.is_null() && (*s).sa_family == AF_INET6 {
                    let ip = (*s.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte;
                    if ip[..2] != [0xFE, 0xC0] {
                        out.push(std::ffi::CStr::from_ptr((*a).AdapterName.cast()).to_string_lossy().into());
                    }
                }
                d = (*d).Next;
            }
            a = (*a).Next;
        }
    }
    out
}

/// Меняет DNS одной карты только для IPv4 и без командной строки. Пустой список значит «автоматически».
pub fn write_dns(s: &dns::Saved) -> Res<()> {
    let g = parse_guid(&s.guid).ok_or("Неверный номер сетевой карты")?;
    let read = |n: &str| {
        let k = hive(true).open_subkey(format!(r"{TCPIP}\{}", s.guid)).ok()?;
        Some(dns::parse_list(&k.get_value::<String, _>(n).unwrap_or_default()))
    };
    // Карту вынули из компьютера: возвращать нечего.
    let Some(profile) = read("ProfileNameServer") else { return Ok(()) };
    let (mut name, mut prof) = (wide(&dns::join(&s.servers, ",")), wide(&dns::join(&s.profile, ",")));
    let mut set = DNS_INTERFACE_SETTINGS {
        Version: DNS_INTERFACE_SETTINGS_VERSION1,
        Flags: DNS_SETTING_NAMESERVER as u64,
        NameServer: name.as_mut_ptr(),
        ..Default::default()
    };
    if profile != s.profile {
        set.Flags |= DNS_SETTING_PROFILE_NAMESERVER as u64;
        set.ProfileNameServer = prof.as_mut_ptr();
    }
    match unsafe { SetInterfaceDnsSettings(g, &set) } {
        ERROR_SUCCESS => {}
        e => return Err(std::io::Error::from_raw_os_error(e as i32).to_string()),
    }
    // Реестру даём полсекунды догнать.
    for _ in 0..5 {
        if read("NameServer").as_ref() == Some(&s.servers) && read("ProfileNameServer").as_ref() == Some(&s.profile) {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err("настройки не сохранились".into())
}
pub fn flush_dns() -> Res<()> {
    run(system("ipconfig.exe").arg("/flushdns"))
}

// ---- Твики

fn root(r: Root) -> RegKey {
    hive(r == Root::Machine)
}

pub fn tweak_state(i: usize) -> bool {
    let t = &TWEAKS[i];
    let w = &t.writes[0];
    let key = root(w.root).open_subkey(w.path);
    let cur = |v: Val| match (&key, v) {
        (Ok(k), Val::Num(n)) => k.get_value::<u32, _>(w.value).is_ok_and(|x| x == n),
        (Ok(k), Val::Text(s)) => k.get_value::<String, _>(w.value).is_ok_and(|x| x == s),
        (_, Val::None) => false,
        _ => false,
    };
    if cur(w.on) {
        true
    } else if cur(w.off) {
        false
    } else {
        t.default
    }
}

pub fn set_tweak(i: usize, on: bool) -> Res<()> {
    for w in TWEAKS[i].writes {
        let (k, _) = root(w.root).create_subkey(w.path).map_err(|e| e.to_string())?;
        let r = match if on { w.on } else { w.off } {
            Val::Num(n) => k.set_value(w.value, &n),
            Val::Text(s) => k.set_value(w.value, &s),
            Val::None => match k.delete_value(w.value) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                r => r,
            },
        };
        r.map_err(|e| e.to_string())?;
    }
    tell_windows(TWEAKS[i].writes);
    Ok(())
}

/// Без этого панель задач, Проводник и мышь узнают о переменах только после повторного входа.
fn tell_windows(writes: &[Write]) {
    let has = |s: &str| writes.iter().any(|w| w.path.ends_with(s));
    let shout = |topic: &str| {
        let t = wide(topic);
        let mut out = 0;
        unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, t.as_ptr() as isize, SMTO_ABORTIFHUNG, 300, &mut out) };
    };
    if has("Personalize") {
        shout("ImmersiveColorSet");
    }
    if has("Explorer\\Advanced") {
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
        shout("Policy");
    }
    if has("Mouse") {
        let k = root(Root::User).open_subkey(r"Control Panel\Mouse");
        let n = |s: &str| k.as_ref().ok().and_then(|k| k.get_value::<String, _>(s).ok()?.parse::<i32>().ok()).unwrap_or(0);
        let mut v = [n("MouseThreshold1"), n("MouseThreshold2"), n("MouseSpeed")];
        unsafe { SystemParametersInfoW(SPI_SETMOUSE, 0, v.as_mut_ptr().cast(), 0) };
    }
}

// ---- Экран

fn devmode(mode: u32) -> Option<DEVMODEW> {
    let mut d = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    (unsafe { EnumDisplaySettingsW(null(), mode, &mut d) } != 0).then_some(d)
}
/// Текущая частота главного экрана и доступные при том же разрешении.
pub fn refresh_rates() -> (u32, Vec<u32>) {
    let Some(cur) = devmode(ENUM_CURRENT_SETTINGS) else { return (0, vec![]) };
    let mut v: Vec<u32> = (0..)
        .map_while(devmode)
        .filter(|d| (d.dmPelsWidth, d.dmPelsHeight, d.dmBitsPerPel) == (cur.dmPelsWidth, cur.dmPelsHeight, cur.dmBitsPerPel))
        .map(|d| d.dmDisplayFrequency)
        // 0 и 1 значат «как решит драйвер».
        .filter(|hz| *hz > 1)
        .collect();
    v.sort();
    v.dedup();
    (cur.dmDisplayFrequency, v)
}
/// `keep` записывает частоту насовсем, иначе она живёт до перезагрузки.
pub fn set_refresh_rate(hz: u32, keep: bool) -> Res<()> {
    let mut d = devmode(ENUM_CURRENT_SETTINGS).ok_or("Экран не найден")?;
    d.dmDisplayFrequency = hz;
    d.dmFields = DM_DISPLAYFREQUENCY | DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL;
    unsafe {
        if ChangeDisplaySettingsW(&d, CDS_TEST) != DISP_CHANGE_SUCCESSFUL {
            return Err(format!("Монитор не принимает {hz} Гц"));
        }
        if ChangeDisplaySettingsW(&d, if keep { CDS_UPDATEREGISTRY } else { 0 }) != DISP_CHANGE_SUCCESSFUL {
            return Err("Windows не сменила частоту".into());
        }
    }
    Ok(())
}

// ---- Осмотр и игры

pub fn checkup() -> Res<checkup::Facts> {
    let out = system(r"WindowsPowerShell\v1.0\powershell.exe").args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", checkup::SCRIPT]).output();
    let mut f = checkup::parse(&String::from_utf8_lossy(&out.map_err(|e| e.to_string())?.stdout))?;
    let gpu = system("nvidia-smi.exe").args(["--query-gpu=pcie.link.width.current,pcie.link.width.max,utilization.gpu", "--format=csv,noheader,nounits"]).output();
    f.lanes = gpu.ok().and_then(|o| checkup::parse_lanes(&String::from_utf8_lossy(&o.stdout)));
    Ok(f)
}

/// Программа, чьё активное окно закрывает весь монитор вместе с панелью задач.
pub fn front_app() -> crate::game::Front {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_null() || IsIconic(h) != 0 {
            return Option::None;
        }
        let (mut r, mut at) = (RECT::default(), POINT::default());
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetClientRect(h, &mut r) == 0 || ClientToScreen(h, &mut at) == 0 || GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) == 0 {
            return Option::None;
        }
        let s = m.rcMonitor;
        if at.x > s.left || at.y > s.top || at.x + r.right < s.right || at.y + r.bottom < s.bottom {
            return Option::None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return Option::None;
        }
        let mut path = [0u16; 1024];
        let mut n = path.len() as u32;
        let ok = QueryFullProcessImageNameW(p, 0, path.as_mut_ptr(), &mut n) != 0;
        CloseHandle(p);
        let path = String::from_utf16_lossy(&path[..n as usize]);
        ok.then(|| (path.rsplit('\\').next().unwrap_or_default().to_string(), pid))
    }
}

pub fn alive(pid: u32) -> bool {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return false;
        }
        let mut code = 0;
        let ok = GetExitCodeProcess(p, &mut code) != 0 && code == STILL_ACTIVE as u32;
        CloseHandle(p);
        ok
    }
}

// ---- Корзина

pub fn recycle_bin_bytes() -> u64 {
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    if unsafe { SHQueryRecycleBinW(null(), &mut i) } == 0 { i.i64Size.max(0) as u64 } else { 0 }
}
pub fn empty_recycle_bin() -> Res<()> {
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    if recycle_bin_bytes() == 0 {
        return Ok(());
    }
    (unsafe { SHEmptyRecycleBinW(null_mut(), null(), flags) } >= 0).then_some(()).ok_or("Корзину не удалось очистить".into())
}

// ---- Своё

/// Номер пользователя в Windows. В отличие от имени он не меняется при переименовании.
pub(super) fn user_sid() -> Res<String> {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last_error());
        }
        let (mut buf, mut n) = ([0u64; 32], 0);
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut n);
        let err = last_error();
        CloseHandle(token);
        let mut p = null_mut();
        if ok == 0 || ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut p) == 0 {
            return Err(err);
        }
        let s = from_wide(p);
        LocalFree(p.cast());
        Ok(s)
    }
}

/// Права администратора могли дать от имени другого человека: тогда задача ждала бы его входа, а не нашего.
pub(super) fn same_user() -> bool {
    let (mut p, mut n) = (null_mut(), 0);
    let name = unsafe {
        if WTSQuerySessionInformationW(null_mut(), WTS_CURRENT_SESSION, WTSUserName, &mut p, &mut n) == 0 {
            return true;
        }
        let s = from_wide(p);
        WTSFreeMemory(p.cast());
        s.to_lowercase()
    };
    let me = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
    name.is_empty() || me.is_empty() || name == me
}

pub(super) fn exe_place(exe: &std::path::Path) -> Option<autostart::Place> {
    use autostart::Drive;
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let temp: Vec<PathBuf> = [env("LOCALAPPDATA").map(|d| d.join("Temp")), env("TEMP")].into_iter().flatten().filter(|t| t.is_absolute()).collect();
    let downloads = unsafe {
        let mut p = null_mut();
        let r = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, null_mut(), &mut p);
        let s = from_wide(p);
        CoTaskMemFree(p.cast());
        (r == 0 && !s.is_empty()).then(|| PathBuf::from(s))
    };
    let exe = exe.to_string_lossy();
    let drive = match unsafe { GetDriveTypeW(wide(exe.get(..3).unwrap_or_default()).as_ptr()) } {
        DRIVE_REMOTE => Drive::Network,
        DRIVE_REMOVABLE | DRIVE_CDROM => Drive::Removable,
        _ => Drive::Fixed,
    };
    autostart::place(&exe, &temp, downloads.as_deref(), drive)
}

/// Ставит подписанный драйвер PawnIO. winget сам сверяет хеш установщика.
pub fn install_driver() -> Res<()> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
    let winget = base.join(r"Microsoft\WindowsApps\winget.exe");
    let out = Command::new(winget)
        .creation_flags(NO_WINDOW)
        .args(["install", "--id", "namazso.PawnIO", "-e", "--silent", "--source", "winget"])
        .args(["--accept-package-agreements", "--accept-source-agreements"])
        .output()
        .map_err(|_| "В Windows нет winget. Поставьте драйвер с сайта pawnio.eu".to_string())?;
    out.status.success().then_some(()).ok_or(format!(
        "winget не поставил драйвер, код {:#x}. Поставьте его с сайта pawnio.eu",
        out.status.code().unwrap_or(-1)
    ))
}

/// Скачивает по HTTPS тем curl, что идёт с Windows. О себе ничего не сообщаем.
fn curl() -> Command {
    let mut c = system("curl.exe");
    c.args(["--proto", "=https", "--tlsv1.2", "-fsSL", "--connect-timeout", "15", "-A", "tyaga"]);
    c
}
fn answer(c: &mut Command) -> Res<Vec<u8>> {
    let o = c.output().map_err(|e| format!("curl не запустился: {e}"))?;
    match o.status.code() {
        Some(0) => Ok(o.stdout),
        Some(22) => Err("на GitHub пока нет выпусков или он отказал".into()),
        Some(5 | 6 | 7 | 28) => Err("нет связи с GitHub".into()),
        code => Err(format!("не скачалось, код curl {}", code.unwrap_or(-1))),
    }
}
pub fn fetch(url: &str) -> Res<Vec<u8>> {
    answer(curl().args(["--max-time", "30", "--max-filesize", "2000000", url]))
}
pub fn download(url: &str, to: &std::path::Path) -> Res<()> {
    answer(curl().args(["--max-time", "900", "--max-filesize", "200000000", "-o"]).arg(to).arg(url)).map(drop)
}
pub fn unzip(zip: &std::path::Path, to: &std::path::Path) -> Res<()> {
    run(system("tar.exe").arg("-xf").arg(zip).arg("-C").arg(to)).map_err(|e| format!("архив не распаковался: {e}"))
}

/// Системная утилита или оснастка по имени файла из System32.
pub fn tool(name: &str) {
    let mut c = if name.ends_with(".msc") { system("mmc.exe") } else { system(name) };
    if name.ends_with(".msc") {
        c.arg(name);
    }
    let _ = c.spawn();
}

/// Открывает ссылку или папку через Проводник, то есть без прав администратора.
pub fn open(target: &str) {
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or(r"C:\Windows".into());
    let _ = Command::new(root.join("explorer.exe")).arg(target).spawn();
}

fn now() -> SYSTEMTIME {
    let mut t = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut t) };
    t
}
pub fn minute_of_day() -> u16 {
    let t = now();
    t.wHour * 60 + t.wMinute
}
pub fn stamp() -> String {
    let t = now();
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

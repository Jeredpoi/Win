// Ноутбук: вентиляторами распоряжается прошивка, а программа производителя лишь переключает её режимы.
// Здесь те же вызовы, что у Armoury Crate, Vantage, Omen Gaming Hub, PredatorSense и Alienware Command Center.
// Номера взяты из драйверов Linux (asus-wmi, lenovo-wmi-*, hp-wmi, acer-wmi, alienware-wmi, msi-wmi-platform).
//
// Всё идёт в своём потоке: вызов прошивки бывает долгим и не должен задерживать датчики.
using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Management;
using System.Runtime.InteropServices;
using System.Threading;
using Microsoft.Win32.SafeHandles;

static class Laptop
{
    const string Quiet = "quiet", Balanced = "balanced", Performance = "performance", Custom = "custom";

    static readonly object Lock = new object();
    static readonly AutoResetEvent Go = new AutoResetEvent(false);
    static Thread thread;
    static volatile bool quit;
    static string json;
    /// Чего просит основная программа. Пустой режим значит «как было до нас».
    static string wantMode;
    static bool wantFull, asked;

    /// Пусто, если это не ноутбук.
    public static string Json { get { lock (Lock) return json; } }

    public static void Start()
    {
        thread = new Thread(Run) { IsBackground = true, Name = "laptop" };
        thread.Start();
    }

    public static void Want(string mode, bool full)
    {
        lock (Lock) { wantMode = mode == "auto" ? null : mode; wantFull = full; asked = true; }
        Go.Set();
    }

    /// Вернуть режим, который был до нас.
    public static void Stop()
    {
        quit = true;
        Go.Set();
        thread?.Join(2000);
    }

    static void Run()
    {
        try
        {
            if (!IsLaptop()) return;
            var pc = First(@"root\cimv2", "SELECT Manufacturer, Model FROM Win32_ComputerSystem");
            var maker = Text(pc, "Manufacturer");
            var model = Text(pc, "Model");
            // У Lenovo в модели номер вроде 82JU, а имя лежит в версии.
            if (maker.ToUpperInvariant().Contains("LENOVO"))
            {
                var v = Text(First(@"root\cimv2", "SELECT Version FROM Win32_ComputerSystemProduct"), "Version");
                if (v.Length > 3) model = v;
            }
            var board = Text(First(@"root\cimv2", "SELECT Product FROM Win32_BaseBoard"), "Product");
            Firmware fw = null;
            try { fw = Firmware.Find(maker.ToUpperInvariant(), board.Trim().ToUpperInvariant()); }
            catch (Exception e) { Console.Error.WriteLine(e.Message); }

            string was = null, set = null;
            bool full = false, touched = false;
            int at = 0;
            if (fw != null) was = Try(fw.Mode);
            while (true)
            {
                string mode; bool f, a;
                lock (Lock) { mode = wantMode; f = wantFull; a = asked; asked = false; }
                if (quit) { mode = null; f = false; a = touched; }
                if (mode == null && !touched) a = false;
                // Omen сам забывает режим через две минуты, ему напоминаем. С остальными не спорим:
                // человек мог нажать Fn+Q.
                if (!a && touched && set != null && fw.Forgets && unchecked(Environment.TickCount - at) > 60000) { a = true; mode = set; f = full; }
                if (a && fw != null && fw.Modes.Length > 0)
                {
                    var next = mode ?? was ?? Balanced;
                    if (next != Custom && !fw.Modes.Contains(next)) next = Balanced;
                    try
                    {
                        if (full && !f) fw.Full(false);
                        fw.Set(next);
                        // Смена режима сбрасывает и обдув, поэтому он последним.
                        if (f && fw.CanFull) fw.Full(true);
                        full = f && fw.CanFull;
                        touched = mode != null || full;
                        set = mode == null ? null : next;
                    }
                    catch (Exception e) { Console.Error.WriteLine(e.Message); }
                    at = Environment.TickCount;
                }
                if (quit) return;
                var line = Describe(maker, model, fw, set, full);
                lock (Lock) json = line;
                Go.WaitOne(2000);
            }
        }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }

    static T Try<T>(Func<T> f) where T : class
    {
        try { return f(); } catch (Exception e) { Console.Error.WriteLine(e.Message); return null; }
    }

    static string Describe(string maker, string model, Firmware fw, string set, bool full)
    {
        var fans = fw == null ? null : Try(fw.Fans);
        var mode = fw == null ? null : Try(fw.Mode) ?? set;
        GetSystemPowerStatus(out var p);
        return "{\"maker\":" + Program.Str(maker) + ",\"model\":" + Program.Str(model)
            + ",\"fans\":[" + string.Join(",", (fans ?? new List<Fan>()).Select(f => "{\"name\":" + Program.Str(f.Name) + ",\"rpm\":" + f.Rpm + "}")) + "]"
            + ",\"modes\":[" + string.Join(",", (fw?.Modes ?? new string[0]).Select(Program.Str)) + "]"
            + ",\"mode\":" + (mode == null ? "null" : Program.Str(mode))
            + ",\"full\":" + (fw != null && fw.CanFull ? full ? "true" : "false" : "null")
            + ",\"ac\":" + (p.Ac == 0 ? "false" : "true")
            + ",\"battery\":" + (p.Percent <= 100 ? p.Percent.ToString() : "null") + "}";
    }

    static bool IsLaptop()
    {
        var box = First(@"root\cimv2", "SELECT ChassisTypes FROM Win32_SystemEnclosure");
        // Portable, Laptop, Notebook, Sub Notebook, Convertible, Detachable.
        int[] kinds = { 8, 9, 10, 14, 31, 32 };
        return box?["ChassisTypes"] is ushort[] t && t.Any(x => kinds.Contains(x));
    }

    static ManagementObject First(string space, string query)
    {
        try { using var s = new ManagementObjectSearcher(space, query); return s.Get().Cast<ManagementObject>().FirstOrDefault(); }
        catch (Exception e) { Console.Error.WriteLine(e.Message); return null; }
    }

    static string Text(ManagementBaseObject o, string name)
    {
        try { return (o?[name] as string ?? "").Trim(); } catch { return ""; }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Power { public byte Ac, Flag, Percent, Saver; public uint Life, FullLife; }
    [DllImport("kernel32.dll")] static extern bool GetSystemPowerStatus(out Power p);

    sealed class Fan { public string Name; public int Rpm; }

    /// Одна прошивка. Всё, чего мы о ней не знаем наверняка, остаётся выключенным.
    abstract class Firmware
    {
        public string[] Modes = new string[0];
        public bool CanFull, Forgets;
        /// `null`, если прошивка не говорит.
        public virtual string Mode() => null;
        public virtual void Set(string mode) { }
        public virtual void Full(bool on) { }
        public abstract List<Fan> Fans();

        public static Firmware Find(string maker, string board)
        {
            if (maker.Contains("ASUS")) return Asus.Open();
            if (maker.Contains("LENOVO")) return Lenovo.Open();
            if (maker == "HP" || maker.Contains("HEWLETT")) return Hp.Open(board);
            if (maker.Contains("ACER")) return Acer.Open();
            if (maker.Contains("MICRO-STAR") || maker.StartsWith("MSI")) return Msi.Open();
            if (maker.Contains("DELL") || maker.Contains("ALIENWARE")) return Dell.Open();
            return null;
        }

        protected static string Name(int i) => i == 0 ? "Процессор" : i == 1 ? "Видеокарта" : "Средний";

        protected static List<Fan> List(IEnumerable<int> rpm) =>
            rpm.Select((r, i) => new Fan { Name = Name(i), Rpm = r }).Where(f => f.Rpm >= 0 && f.Rpm < 12000).ToList();
    }

    /// Класс WMI из прошивки. Методы зовём по номеру: он одинаков, а имена у моделей гуляют.
    sealed class Acpi
    {
        readonly ManagementObject me;
        readonly Dictionary<int, string> byId = new Dictionary<int, string>();

        Acpi(ManagementObject o, ManagementClass c)
        {
            me = o;
            foreach (var m in c.Methods)
                foreach (var q in m.Qualifiers)
                    if (q.Name == "WmiMethodId") byId[Convert.ToInt32(q.Value)] = m.Name;
        }

        public static Acpi Open(string name, string guid = null)
        {
            var c = Class(name) ?? (guid == null ? null : ByGuid(guid));
            if (c == null) return null;
            var o = First(@"root\WMI", "SELECT * FROM " + c.ClassPath.ClassName);
            return o == null ? null : new Acpi(o, c);
        }

        static ManagementClass Class(string name)
        {
            try { var c = new ManagementClass(@"root\WMI", name, new ObjectGetOptions { UseAmendedQualifiers = true }); c.Get(); return c; }
            catch { return null; }
        }

        static ManagementClass ByGuid(string guid)
        {
            using var s = new ManagementObjectSearcher(@"root\WMI", "SELECT * FROM meta_class");
            foreach (ManagementClass c in s.Get())
                foreach (var q in c.Qualifiers)
                    if (q.Name.Equals("guid", StringComparison.OrdinalIgnoreCase) && (q.Value as string ?? "").Trim('{', '}').Equals(guid, StringComparison.OrdinalIgnoreCase))
                        return Class(c.ClassPath.ClassName);
            return null;
        }

        public bool Has(string method) => byId.ContainsValue(method);

        /// Аргументы по порядку, ответ целиком.
        public ManagementBaseObject Call(string method, params object[] args)
        {
            var input = me.GetMethodParameters(method);
            var i = 0;
            if (input != null)
                foreach (var p in input.Properties.Cast<PropertyData>().OrderBy(Order))
                    if (i < args.Length) input[p.Name] = Fit(p, args[i++]);
            return me.InvokeMethod(method, input, new InvokeMethodOptions { Timeout = TimeSpan.FromSeconds(5) });
        }

        public ManagementBaseObject Call(int id, params object[] args)
        {
            if (!byId.TryGetValue(id, out var name)) throw new InvalidOperationException("нет метода " + id);
            return Call(name, args);
        }

        /// Единственное число в ответе.
        public ulong Ask(int id, params object[] args) => Number(Call(id, args));
        public ulong Ask(string method, params object[] args) => Number(Call(method, args));

        static ulong Number(ManagementBaseObject o)
        {
            foreach (var p in o.Properties)
                if (p.Name != "ReturnValue" && p.Value != null && !p.IsArray) return Convert.ToUInt64(p.Value is bool b ? b ? 1 : 0 : p.Value);
            throw new InvalidOperationException("пустой ответ прошивки");
        }

        static int Order(PropertyData p)
        {
            try { foreach (var q in p.Qualifiers) if (q.Name.Equals("ID", StringComparison.OrdinalIgnoreCase)) return Convert.ToInt32(q.Value); } catch { }
            return 99;
        }

        static object Fit(PropertyData p, object v)
        {
            if (p.IsArray || v is ManagementBaseObject) return v;
            var n = Convert.ToUInt64(v);
            switch (p.Type)
            {
                case CimType.UInt64: return n;
                case CimType.SInt32: return unchecked((int)n);
                case CimType.UInt8: return (byte)n;
                case CimType.Boolean: return n != 0;
                default: return (uint)n;
            }
        }
    }

    // ---- ASUS: ROG, TUF, Vivobook, Zenbook

    sealed class Asus : Firmware
    {
        const uint Dsts = 0x53545344, Devs = 0x53564544;
        const uint Policy = 0x00120075, PolicyVivo = 0x00110019;
        static readonly uint[] Speed = { 0x00110013, 0x00110014, 0x00110031 }, Curve = { 0x00110024, 0x00110025, 0x00110032 };
        SafeFileHandle dev;
        uint policy;
        readonly List<uint> speeds = new List<uint>(), curves = new List<uint>();

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr sec, uint make, uint flags, IntPtr t);
        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool DeviceIoControl(SafeFileHandle h, uint code, byte[] i, int il, byte[] o, int ol, out int got, IntPtr ov);

        public static Firmware Open()
        {
            var h = CreateFile(@"\\.\ATKACPI", 0xC0000000, 3, IntPtr.Zero, 3, 0x80, IntPtr.Zero);
            if (h.IsInvalid) return null;
            var a = new Asus { dev = h };
            a.speeds.AddRange(Speed.Where(a.Present));
            a.policy = a.Present(Policy) ? Policy : a.Present(PolicyVivo) ? PolicyVivo : 0;
            if (a.policy != 0) a.Modes = new[] { Quiet, Balanced, Performance };
            // Прошивка отдаёт заводской график, только если умеет принимать свой.
            a.curves.AddRange(Curve.Where(c => { var b = a.Call(Dsts, c, new byte[4]); return b[0] >= 10 && b[0] < b[7] && b[7] <= 110 && b[15] > 0 && b[15] <= 100; }));
            a.CanFull = a.policy == Policy && a.curves.Count > 0;
            return a;
        }

        byte[] Call(uint method, uint id, byte[] args)
        {
            var i = new byte[12 + args.Length];
            BitConverter.GetBytes(method).CopyTo(i, 0);
            BitConverter.GetBytes(4 + args.Length).CopyTo(i, 4);
            BitConverter.GetBytes(id).CopyTo(i, 8);
            args.CopyTo(i, 12);
            var o = new byte[16];
            if (!DeviceIoControl(dev, 0x0022240C, i, i.Length, o, o.Length, out _, IntPtr.Zero)) throw new IOException("ATKACPI не отвечает");
            return o;
        }

        uint Get(uint id) => BitConverter.ToUInt32(Call(Dsts, id, new byte[4]), 0);
        bool Present(uint id) { var v = Get(id); return (v & 0x10000) != 0 && v < 0x80000000; }

        public override List<Fan> Fans() => speeds.Select(id => new Fan { Name = Name(Array.IndexOf(Speed, id)), Rpm = (int)(Get(id) & 0xFFFF) * 100 }).Where(f => f.Rpm <= 12000).ToList();

        public override void Set(string mode)
        {
            var n = mode == Quiet ? 2 : mode == Performance ? 1 : 0;
            // У Vivobook тихий и быстрый поменяны местами.
            if (policy == PolicyVivo && n > 0) n = 3 - n;
            Call(Devs, policy, BitConverter.GetBytes(n));
        }

        /// Свой график живёт до следующей смены режима, поэтому выключать его отдельно не нужно.
        public override void Full(bool on)
        {
            if (!on) return;
            byte[] curve = { 30, 40, 50, 60, 70, 80, 90, 100, 100, 100, 100, 100, 100, 100, 100, 100 };
            foreach (var c in curves) Call(Devs, c, curve);
        }
    }

    // ---- Lenovo: Legion, LOQ, IdeaPad Gaming

    sealed class Lenovo : Firmware
    {
        const uint FanFull = 0x04020000, FanRpm = 0x04030000;
        Acpi zone, other, fan;
        readonly List<uint> rpm = new List<uint>();
        bool fullByFeature;

        public static Firmware Open()
        {
            var l = new Lenovo { zone = Acpi.Open("LENOVO_GAMEZONE_DATA", "887B54E3-DDDC-4B2C-8B88-68A26A8835D0"), other = Acpi.Open("LENOVO_OTHER_METHOD"), fan = Acpi.Open("LENOVO_FAN_METHOD") };
            if (l.zone == null) return null;
            if (l.zone.Ask(43) > 0) l.Modes = new[] { Quiet, Balanced, Performance };
            if (l.other != null)
            {
                for (uint i = 1; i <= 4; i++) if (Supported(FanRpm + i)) l.rpm.Add(FanRpm + i);
                l.fullByFeature = Supported(FanFull);
            }
            l.CanFull = l.fullByFeature || l.fan != null && l.fan.Has("Fan_Set_FullSpeed") && l.fan.Has("Fan_Get_FullSpeed");
            return l;
        }

        static bool Supported(uint id)
        {
            var o = First(@"root\WMI", "SELECT * FROM LENOVO_CAPABILITY_DATA_00 WHERE IDs = " + id);
            return o != null && (Convert.ToUInt32(o["Capability"]) & 1) != 0;
        }

        public override List<Fan> Fans()
        {
            if (rpm.Count > 0) return List(rpm.Select(id => (int)other.Ask(17, id)));
            if (fan == null || !fan.Has("Fan_GetCurrentFanSpeed")) return new List<Fan>();
            return List(new uint[] { 0, 1 }.Select(i => (int)fan.Ask("Fan_GetCurrentFanSpeed", i)));
        }

        public override string Mode()
        {
            if (Modes.Length == 0) return null;
            switch (zone.Ask(45))
            {
                case 1: return Quiet;
                case 2: return Balanced;
                case 3: case 0xE0: return Performance;
                case 255: return Custom;
                default: return null;
            }
        }

        public override void Set(string mode) => zone.Call(44, mode == Quiet ? 1u : mode == Performance ? 3u : mode == Custom ? 255u : 2u);

        public override void Full(bool on)
        {
            if (fullByFeature) other.Call(18, FanFull, on ? 1u : 0u);
            else fan.Call("Fan_Set_FullSpeed", on ? 1u : 0u);
        }
    }

    // ---- HP: Omen и Victus

    sealed class Hp : Firmware
    {
        // Платы, на которых эти команды проверили люди. На остальных только смотрим.
        static readonly string[] OmenOld = ("84DA 84DB 84DC 8572 8573 8574 8575 8600 8601 8602 8603 8604 8605 8606 8607 860A 8746 8747 8748 8749 874A 8786 8787 8788 878A "
            + "878B 878C 87B5 886B 886C 88C8 88CB 88D1 88F4 88F5 88F6 88F7 88FD 88FE 88FF 8900 8901 8902 8912 8917 8918 8949 894A 89EB 8A15 8A17 8A18 8A42 8A43 8BAD 8C58 8E41").Split(' ');
        static readonly string[] OmenV0 = "8607 8746 8747 8748 8749 874A".Split(' ');
        static readonly string[] Victus = "88EE 88F8 8A25 8A26".Split(' ');
        static readonly string[] VictusS = "8A3D 8B2F 8BBE 8BD4 8BD5 8C30 8C99 8C9A 8C9C 8DE1".Split(' ');
        static readonly string[] OmenNew = "88D2 8902 8A44 8A4D 8BAA 8BA9 8BAB 8BB3 8BC2 8BCA 8BCD 8C76 8C77 8C78 8CC0 8D24 8D26 8D3F 8D40 8D41 8D42 8D87 8D88 8DD0 8DD6 8E35 8E41".Split(' ');
        ManagementObject bios;
        ManagementClass input;
        byte quiet, balanced, performance;
        bool table;

        public static Firmware Open(string board)
        {
            var o = First(@"root\WMI", "SELECT * FROM hpqBIntM");
            if (o == null) return null;
            var h = new Hp { bios = o, input = new ManagementClass(@"root\WMI", "hpqBDataIn", null) };
            h.table = VictusS.Contains(board) || OmenNew.Contains(board);
            if (VictusS.Contains(board)) h.Know(0, 0, 1);
            else if (Victus.Contains(board)) h.Know(3, 0, 1);
            else if (OmenNew.Contains(board)) h.Know(0x30, 0x30, 0x31);
            else if (OmenOld.Contains(board))
            {
                var v = OmenV0.Contains(board) ? 0 : h.Send(0x28, new byte[8], 128)?[3] ?? 255;
                if (v == 0) h.Know(0, 0, 1);
                else if (v == 1) h.Know(0x30, 0x30, 0x31);
            }
            h.CanFull = h.Modes.Length > 0 && h.Send(0x26, new byte[4], 4) != null;
            h.Forgets = h.Modes.Length > 0;
            return h;
        }

        void Know(byte q, byte b, byte p)
        {
            (quiet, balanced, performance) = (q, b, p);
            Modes = q == b ? new[] { Balanced, Performance } : new[] { Quiet, Balanced, Performance };
        }

        /// `null`, если BIOS такой команды не знает.
        byte[] Send(uint kind, byte[] data, int size)
        {
            using var i = input.CreateInstance();
            i["Sign"] = new byte[] { 0x53, 0x45, 0x43, 0x55 };
            i["Command"] = 0x20008u;
            i["CommandType"] = kind;
            i["Size"] = (uint)data.Length;
            i["hpqBData"] = data;
            var name = "hpqBIOSInt" + size;
            var args = bios.GetMethodParameters(name);
            args["InData"] = i;
            using var res = bios.InvokeMethod(name, args, new InvokeMethodOptions { Timeout = TimeSpan.FromSeconds(5) });
            if (!(res["OutData"] is ManagementBaseObject o) || Convert.ToUInt32(o["rwReturnCode"]) != 0) return null;
            return size == 0 ? new byte[0] : o["Data"] as byte[];
        }

        public override List<Fan> Fans()
        {
            if (table)
            {
                var t = Send(0x2D, new byte[1], 128);
                return t == null ? new List<Fan>() : List(new[] { t[0] * 100, t[1] * 100 });
            }
            return List(new byte[] { 0, 1 }.Select(n => { var d = Send(0x11, new byte[] { n, 0, 0, 0 }, 4); return d == null || d.Length < 4 ? -1 : d[2] << 8 | d[3]; }));
        }

        public override void Set(string mode)
        {
            // Запрос числа вентиляторов заодно включает режим «настроено человеком».
            Send(0x10, new byte[1], 4);
            if (Send(0x1A, new byte[] { 0xFF, mode == Quiet ? quiet : mode == Performance ? performance : balanced }, 0) == null) throw new IOException("BIOS не принял режим");
        }

        public override void Full(bool on)
        {
            Send(0x27, new byte[] { (byte)(on ? 1 : 0), 0, 0, 0 }, 0);
            // Новым Victus нужен второй шаг, чтобы снова считать самим.
            if (!on && table) Send(0x2E, new byte[2], 0);
        }
    }

    // ---- Acer: Predator и Nitro

    sealed class Acer : Firmware
    {
        const uint Profile = 0x0B;
        Acpi wmi;

        public static Firmware Open()
        {
            var a = new Acer { wmi = Acpi.Open("AcerGamingFunction", "7A4DDFE7-5B5D-40B4-8595-4408E0CC7F56") };
            if (a.wmi == null) return null;
            var now = Try<object>(() => a.wmi.Ask(23, Profile));
            if (now is ulong v && (v & 0xFF) == 0 && Known(v >> 8 & 0xFF) != null) a.Modes = new[] { Quiet, Balanced, Performance };
            a.CanFull = a.Modes.Length > 0 && Try<object>(() => a.wmi.Ask(15, 1u)) is ulong b && (b & 0xFF) == 0;
            return a;
        }

        static string Known(ulong v) => v == 0 || v == 6 ? Quiet : v == 1 ? Balanced : v == 4 || v == 5 ? Performance : null;

        static void Check(ulong r) { if ((r & 0xFF) != 0) throw new IOException("прошивка отказала: " + (r & 0xFF)); }

        public override string Mode() => Modes.Length == 0 ? null : Known(wmi.Ask(23, Profile) >> 8 & 0xFF);
        public override void Set(string mode) => Check(wmi.Ask(22, Profile | (ulong)(mode == Quiet ? 0 : mode == Performance ? 4 : 1) << 8));

        public override void Full(bool on)
        {
            var m = on ? 2ul : 1ul;
            Check(wmi.Ask(14, 0x09 | m << 16 | m << 22));
        }

        public override List<Fan> Fans() => List(new uint[] { 2, 6 }.Select(s => { var r = wmi.Ask(5, 1u | s << 8); return (r & 0xFF) != 0 ? -1 : (int)(r >> 8 & 0xFFFF); }));
    }

    // ---- Dell: Alienware и серия G

    sealed class Dell : Firmware
    {
        Acpi wmi;
        readonly List<uint> fans = new List<uint>();
        readonly Dictionary<string, uint> codes = new Dictionary<string, uint>();

        public static Firmware Open()
        {
            var d = new Dell { wmi = Acpi.Open("AWCCWmiMethodFunction", "A70591CE-A997-11DA-B012-B622A1EF5492") };
            if (d.wmi == null) return null;
            var about = d.Info(2);
            uint nf = about & 0xFF, nt = about >> 8 & 0xFF, nu = about >> 16 & 0xFF, np = about >> 24;
            if (Bad(about) || nf > 8 || np > 16) return null;
            for (uint i = 0; i < nf; i++) d.fans.Add(d.Info(3, i) & 0xFF);
            var ids = Enumerable.Range(0, (int)np).Select(i => d.Info(3, nf + nt + nu + (uint)i)).Where(v => !Bad(v)).Select(v => v & 0xFF).ToList();
            void Pick(string m, params uint[] any) { foreach (var x in any) if (ids.Contains(x)) { d.codes[m] = x; return; } }
            Pick(Quiet, 0xA3, 0x96);
            Pick(Balanced, 0xA0, 0x97);
            Pick(Performance, 0xA4, 0x99);
            if (d.codes.ContainsKey(Balanced)) d.Modes = new[] { Quiet, Balanced, Performance }.Where(d.codes.ContainsKey).ToArray();
            return d;
        }

        static bool Bad(uint v) => v >= 0xFFFFFFFE;
        uint Info(uint op, uint arg = 0) => (uint)wmi.Ask(20, op | arg << 8);

        public override List<Fan> Fans() => List(fans.Take(4).Select(f => { var v = Info(5, f); return Bad(v) ? -1 : (int)v; }));
        public override string Mode() { var v = Info(0x0B); return codes.FirstOrDefault(c => c.Value == v).Key; }
        public override void Set(string mode) { if (Bad((uint)wmi.Ask(21, 1u | codes[mode] << 8))) throw new IOException("прошивка не приняла режим"); }
    }

    // ---- MSI: обороты есть в описании, а режимы у каждой модели лежат по-своему, поэтому только показываем

    sealed class Msi : Firmware
    {
        ManagementObject wmi;

        public static Firmware Open()
        {
            var o = First(@"root\WMI", "SELECT * FROM MSI_ACPI");
            return o == null ? null : new Msi { wmi = o };
        }

        public override List<Fan> Fans()
        {
            using var c = new ManagementClass(@"root\WMI", "Package_32", null);
            using var pack = c.CreateInstance();
            pack["Bytes"] = new byte[32];
            var args = wmi.GetMethodParameters("Get_Fan");
            args["Data"] = pack;
            using var res = wmi.InvokeMethod("Get_Fan", args, new InvokeMethodOptions { Timeout = TimeSpan.FromSeconds(5) });
            var b = (res["Data"] as ManagementBaseObject)?["Bytes"] as byte[];
            if (b == null || b.Length < 9 || b[0] == 0) return new List<Fan>();
            var raw = Enumerable.Range(0, 4).Select(i => b[1 + 2 * i] << 8 | b[2 + 2 * i]).ToList();
            // Ноль бывает и у стоящего вентилятора, и у разъёма, которого нет. Первые два есть почти у всех.
            return List(raw.Take(raw[2] > 0 ? 3 : 2).Select(r => r == 0 ? 0 : 480000 / r));
        }
    }
}

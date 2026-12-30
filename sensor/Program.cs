// Помощник: читает датчики и крутит вентиляторы через LibreHardwareMonitorLib.
//
// stdout: одна JSON-строка в секунду.
// stdin:  set <id> <процент> | auto <id> | laptop <режим|auto> <0|1> | ping | quit
//
// Если stdin закрылся, основная программа замолчала, опрос железа завис, ПК уходит в сон
// или человек выходит из Windows, все вентиляторы возвращаются под управление BIOS.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.Reflection;
using System.Text;
using System.Threading;
using LibreHardwareMonitor.Hardware;
using LibreHardwareMonitor.Hardware.Storage;
using LibreHardwareMonitor.PawnIo;
using Microsoft.Win32;

static class Program
{
    /// Сколько молчит основная программа и сколько длится один опрос, прежде чем мы вмешаемся.
    const int SilenceMs = 15000, HangMs = 15000;
    /// Если вернуть BIOS уже нельзя, оставляем вентиляторы платы на этой скорости.
    const float SafePercent = 70;

    static readonly object Gate = new object(), Releasing = new object();
    static readonly Dictionary<string, ISensor> Controls = new Dictionary<string, ISensor>();
    static readonly HashSet<string> Taken = new HashSet<string>();
    static readonly HashSet<IHardware> Broken = new HashSet<IHardware>();
    /// Последнее указание для каждого вентилятора, `null` значит «отдать BIOS».
    static readonly Dictionary<string, float?> Wishes = new Dictionary<string, float?>();
    static readonly ManualResetEvent Quit = new ManualResetEvent(false);
    static readonly AutoResetEvent Wake = new AutoResetEvent(false);
    static Mutex bus;
    static bool lost;
    static int lastCommand, lastPass, mutedAt, checking;
    static volatile bool muted;

    static int Main()
    {
        Console.OutputEncoding = new UTF8Encoding(false);
        // Прошлый помощник мог ещё не вернуть вентиляторы: два сразу испортят друг другу исходные настройки платы.
        if (!OnlyCopy()) { Emit("{\"error\":\"вентиляторами уже управляет другая копия «Тяги»\"}"); return 1; }
        // Игра не должна отнимать время у охлаждения.
        try { Process.GetCurrentProcess().PriorityClass = ProcessPriorityClass.AboveNormal; } catch { }

        // Полный опрос SMART каждую секунду не нужен никому, а дискам мешает засыпать.
        StorageDevice.ThrottleInterval = TimeSpan.FromSeconds(10);
        var computer = new Computer
        {
            IsCpuEnabled = true,
            IsGpuEnabled = true,
            IsMotherboardEnabled = true,
            IsControllerEnabled = true,
            IsMemoryEnabled = true,
            IsStorageEnabled = true,
        };
        try { computer.Open(); }
        catch (Exception e) { Emit("{\"error\":" + Str(e.Message) + "}"); return 1; }
        try { bus = Mutex.OpenExisting("Global\\Access_ISABUS.HTP.Method"); } catch { }
        lost = Held.Exists();

        lastCommand = lastPass = Environment.TickCount;
        AppDomain.CurrentDomain.ProcessExit += (_, __) => ReleaseAll();
        try
        {
            SystemEvents.SessionEnded += (_, __) => LetGo(int.MaxValue);
            SystemEvents.PowerModeChanged += (_, e) => { if (e.Mode == PowerModes.Suspend) LetGo(5000); };
        }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
        Laptop.Start();
        new Thread(ReadCommands) { IsBackground = true }.Start();
        using var watchdog = new Timer(_ => Check(), null, 1000, 1000);

        try
        {
            while (!Quit.WaitOne(0))
            {
                var began = Environment.TickCount;
                string line = null;
                lock (Gate)
                {
                    Volatile.Write(ref lastPass, Environment.TickCount);
                    Broken.Clear();
                    foreach (var hw in computer.Hardware) Update(hw);
                    try { line = Snapshot(computer); }
                    catch (Exception e) { Console.Error.WriteLine(e.Message); }
                }
                Volatile.Write(ref lastPass, Environment.TickCount);
                // Вне блокировки: если основная программа зависла и не читает stdout,
                // запись встанет, но сторож всё равно сработает.
                if (line != null) Emit(line);
                Volatile.Write(ref lastPass, Environment.TickCount);
                // Ровно раз в секунду, а указания выполняем сразу, как придут.
                while (true)
                {
                    Obey();
                    var left = Math.Max(250, 1000 - Since(began));
                    if (WaitHandle.WaitAny(new WaitHandle[] { Quit, Wake }, left) != 1) break;
                    if (Since(began) >= 1000) { Obey(); break; }
                }
            }
        }
        // Без этого необработанная ошибка уронила бы процесс, не вернув вентиляторы.
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
        Laptop.Stop();
        lock (Gate)
        {
            ReleaseAll();
            if (Taken.Count > 0) ReleaseAll();
            // Close() вернул бы плате «исходное» состояние, а оно у нас теперь неверное.
            if (!lost) try { computer.Close(); } catch (Exception e) { Console.Error.WriteLine(e.Message); }
        }
        return Taken.Count == 0 ? 0 : 2;
    }

    static int Since(int tick) => unchecked(Environment.TickCount - tick);

    static Mutex single;
    static bool OnlyCopy()
    {
        try { single = new Mutex(false, "Global\\Tyaga-sensor"); return single.WaitOne(8000); }
        catch (AbandonedMutexException) { return true; }
        catch (UnauthorizedAccessException) { return false; }
    }

    /// Сторож: раз в секунду смотрит, жива ли основная программа и не завис ли опрос.
    static void Check()
    {
        var silent = Since(Volatile.Read(ref lastCommand)) > SilenceMs;
        var hung = Since(Volatile.Read(ref lastPass)) > HangMs;
        if (!silent && !hung || Taken.Count == 0 || Interlocked.Exchange(ref checking, 1) == 1) return;
        try
        {
            // Опрос железа мог зависнуть вместе с блокировкой. Вентиляторы важнее: отдаём их и выходим.
            if (Monitor.TryEnter(Gate, 2000))
                try { ReleaseAll(); } finally { Monitor.Exit(Gate); }
            else Bail();
        }
        finally { Volatile.Write(ref checking, 0); }
    }

    /// Сон и выход из Windows: отдаём вентиляторы и какое-то время не берём обратно.
    static void LetGo(int ms)
    {
        mutedAt = unchecked(Environment.TickCount + ms);
        muted = true;
        if (Monitor.TryEnter(Gate, 1500))
            try { ReleaseAll(); } finally { Monitor.Exit(Gate); }
        else ReleaseAll();
    }

    static void Bail()
    {
        ReleaseAll();
        Environment.Exit(Taken.Count == 0 ? 0 : 2);
    }

    /// Просим основной поток закончить, а если он завис, заканчиваем за него.
    static void Finish()
    {
        Quit.Set();
        if (Monitor.TryEnter(Gate, 2500)) Monitor.Exit(Gate);
        else Bail();
    }

    /// Только читает: ждать здесь железо нельзя, иначе за ним потеряется и «quit».
    static void ReadCommands()
    {
        try
        {
            string line;
            while ((line = Console.In.ReadLine()) != null)
            {
                var p = line.Trim().Split(' ');
                if (p[0] == "quit") break;
                Volatile.Write(ref lastCommand, Environment.TickCount);
                if (p[0] == "laptop" && p.Length == 3) { Laptop.Want(p[1], p[2] == "1"); continue; }
                float? want = null;
                if (p[0] == "set" && p.Length == 3 && float.TryParse(p[2], NumberStyles.Float, CultureInfo.InvariantCulture, out var v)
                    && !float.IsNaN(v)) want = v;
                else if (p[0] != "auto" || p.Length != 2) continue;
                lock (Wishes) Wishes[p[1]] = want;
                Wake.Set();
            }
        }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
        Finish();
    }

    static void Obey()
    {
        KeyValuePair<string, float?>[] list;
        lock (Wishes) { list = Wishes.ToArray(); Wishes.Clear(); }
        if (list.Length == 0) return;
        if (muted && unchecked(mutedAt - Environment.TickCount) <= 0) muted = false;
        lock (Gate)
            foreach (var w in list)
                try
                {
                    if (w.Value is float v) { if (!muted && !Quit.WaitOne(0)) Set(w.Key, v); }
                    else Release(w.Key);
                }
                catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }

    static void Set(string id, float v)
    {
        if (!Controls.TryGetValue(id, out var s)) return;
        var c = s.Control;
        v = Math.Max(c.MinSoftwareValue, Math.Min(c.MaxSoftwareValue, v));
        // Одинаковое значение библиотека в плату не пишет, а после сна плата его уже забыла.
        if (c.ControlMode == ControlMode.Software && v == c.SoftwareValue) v += v > 50 ? -0.01f : 0.01f;
        Taken.Add(id);
        if (!lost && OnBoard(s)) Held.Mark();
        Write(s, () => c.SetSoftware(v));
    }

    static bool OnBoard(ISensor s) => !s.Hardware.HardwareType.ToString().StartsWith("Gpu");

    static bool Release(string id)
    {
        if (!Taken.Contains(id) || !Controls.TryGetValue(id, out var s)) return true;
        // Исходное состояние платы потеряно вместе с прошлым помощником: держим безопасную скорость.
        var done = lost && OnBoard(s)
            ? Write(s, () => s.Control.SetSoftware(s.Control.SoftwareValue == SafePercent ? SafePercent - 0.01f : SafePercent))
            : Write(s, () => { Nuvoton.SoftRestore(s); Ite.SoftRestore(s); Nuvoton.FixRestore(s); s.Control.SetDefault(); });
        if (!done)
        {
            // Шина занята: вентилятор остаётся за нами, на следующем круге попробуем ещё раз.
            lock (Wishes) if (!Wishes.ContainsKey(id)) Wishes[id] = null;
            return false;
        }
        Taken.Remove(id);
        if (!lost && !Taken.Any(t => OnBoard(Controls[t]))) Held.Clear();
        return true;
    }

    static void ReleaseAll()
    {
        if (!Monitor.TryEnter(Releasing, 1500)) return;
        try
        {
            // Если шина платы занята, ждём её один раз, а не на каждом вентиляторе. Карте она не нужна.
            foreach (var id in Taken.OrderBy(t => Controls.TryGetValue(t, out var s) && OnBoard(s)).ToArray())
            {
                try { if (!Release(id)) break; }
                catch (Exception e) { Console.Error.WriteLine(e.Message); }
            }
        }
        finally { Monitor.Exit(Releasing); }
    }

    /// Шину делят все программы с датчиками. Библиотека ждёт её 10 мс и молча бросает запись,
    /// а нам надо, чтобы скорость и возврат BIOS дошли до платы наверняка.
    static bool Write(ISensor s, Action write)
    {
        if (bus == null || !OnBoard(s)) { write(); return true; }
        try { if (!bus.WaitOne(1500)) return false; }
        catch (AbandonedMutexException) { }
        try { write(); return true; }
        finally { bus.ReleaseMutex(); }
    }

    static void Update(IHardware hw)
    {
        try { hw.Update(); }
        catch (Exception e)
        {
            // Датчики остались с прошлыми числами. Выдавать их за свежие нельзя: по ним крутятся вентиляторы.
            Broken.Add(hw);
            Console.Error.WriteLine(hw.Name + ": " + e.Message);
        }
        foreach (var sub in hw.SubHardware) Update(sub);
    }

    static IEnumerable<IHardware> Flatten(IEnumerable<IHardware> list)
    {
        foreach (var h in list)
        {
            yield return h;
            foreach (var s in Flatten(h.SubHardware)) yield return s;
        }
    }

    static string Snapshot(Computer computer)
    {
        var sensors = new List<string>();
        var controls = new List<string>();
        foreach (var hw in Flatten(computer.Hardware))
        {
            foreach (var s in hw.Sensors)
            {
                var id = s.Identifier.ToString();
                if (s.SensorType == SensorType.Control && s.Control != null)
                {
                    Controls[id] = s;
                    var fan = hw.Sensors.FirstOrDefault(f => f.SensorType == SensorType.Fan && f.Index == s.Index);
                    controls.Add("{\"id\":" + Str(id) + ",\"name\":" + Str(fan?.Name ?? s.Name) + ",\"hw\":" + Str(hw.Name)
                        + ",\"hw_type\":" + Str(hw.HardwareType.ToString()) + ",\"value\":" + Num(s.Value) + ",\"rpm\":" + Num(fan?.Value) + "}");
                    continue;
                }
                if (s.Value == null || Broken.Contains(hw)) continue;
                switch (s.SensorType)
                {
                    case SensorType.Temperature: case SensorType.Load: case SensorType.Fan:
                    case SensorType.Clock: case SensorType.Power: case SensorType.Voltage:
                        break;
                    default: continue;
                }
                sensors.Add("{\"id\":" + Str(id) + ",\"name\":" + Str(s.Name) + ",\"hw\":" + Str(hw.Name) + ",\"hw_type\":"
                    + Str(hw.HardwareType.ToString()) + ",\"kind\":" + Str(s.SensorType.ToString()) + ",\"value\":" + Num(s.Value) + "}");
            }
        }
        return "{\"driver\":" + (PawnIo.IsInstalled && PawnIo.Version >= new Version(2, 1) ? "true" : "false")
            + ",\"lost\":" + (lost ? "true" : "false") + ",\"sensors\":[" + string.Join(",", sensors) + "],\"controls\":[" + string.Join(",", controls) + "]" + (Laptop.Json is string l ? ",\"laptop\":" + l : "") + "}";
    }

    static void Emit(string line) { Console.Out.WriteLine(line); Console.Out.Flush(); }

    static string Num(float? v) => v is float f && !float.IsNaN(f) && !float.IsInfinity(f)
        ? f.ToString("0.###", CultureInfo.InvariantCulture) : "null";

    internal static string Str(string s)
    {
        var b = new StringBuilder("\"");
        foreach (var c in s ?? "")
            if (c == '"' || c == '\\') b.Append('\\').Append(c);
            else if (c < ' ') b.AppendFormat("\\u{0:x4}", (int)c);
            else b.Append(c);
        return b.Append('"').ToString();
    }
}

/// Метка «вентиляторы платы у нас». Живёт до перезагрузки, поэтому следующий помощник узнает,
/// что прошлый упал, не вернув их, и нынешнее состояние платы не от BIOS.
static class Held
{
    const string Name = "TyagaFansHeld";
    static bool marked;

    static RegistryKey Root() => Registry.LocalMachine.OpenSubKey("SOFTWARE", true);

    public static bool Exists()
    {
        try { using var r = Root(); using var k = r?.OpenSubKey(Name); return k != null; }
        catch { return false; }
    }

    public static void Mark()
    {
        if (marked) return;
        marked = true;
        try { using var r = Root(); using var k = r?.CreateSubKey(Name, RegistryKeyPermissionCheck.Default, RegistryOptions.Volatile); }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }

    public static void Clear()
    {
        if (!marked) return;
        marked = false;
        try { using var r = Root(); r?.DeleteSubKey(Name, false); }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }
}

/// LibreHardwareMonitor 0.9.6 на чипах NCT6683/6686/6687 (платы MSI и часть ASRock) возвращает BIOS только на словах:
/// бит ручного режима остаётся, и вентилятор стоит на последней скорости до перезагрузки.
/// В следующей версии это исправлено, до её выхода подсказываем библиотеке, какой бит снять.
static class Nuvoton
{
    const BindingFlags Hidden = BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public;

    /// Вместе с режимом BIOS библиотека пишет в плату проценты, которые стояли там до нас, часто это 100.
    /// Плата начинает с них и спускается ступенями: вентиляторы на пару секунд взвывают.
    /// Подставляем нынешнюю скорость, и плата плавно идёт к своей.
    public static void SoftRestore(ISensor s)
    {
        try
        {
            var chip = s.Hardware.GetType().GetField("_superIO", Hidden)?.GetValue(s.Hardware);
            if (chip == null || chip.GetType().Name != "Nct677X") return;
            if (!(chip.GetType().GetField("_initialFanControlMode", Hidden)?.GetValue(chip) is byte[] mode) || s.Index >= mode.Length) return;
            if (!(chip.GetType().GetField("_initialFanPwmCommand", Hidden)?.GetValue(chip) is byte[] pwm) || s.Index >= pwm.Length) return;
            var name = chip.GetType().GetProperty("Chip", Hidden)?.GetValue(chip)?.ToString() ?? "";
            // В BIOS стояла постоянная скорость: тогда прежние проценты и есть настройка, их не трогаем.
            var fixedSpeed = name.StartsWith("NCT668") ? mode[s.Index] != 0 : (mode[s.Index] & 0xF0) == 0;
            if (fixedSpeed) return;
            pwm[s.Index] = (byte)Math.Round(Math.Max(30, Math.Min(100, s.Control.SoftwareValue)) * 2.55f);
        }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }

    public static void FixRestore(ISensor s)
    {
        try
        {
            const BindingFlags Any = BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public;
            var chip = s.Hardware.GetType().GetField("_superIO", Any)?.GetValue(s.Hardware);
            if (chip == null || s.Index > 7) return;
            var name = chip.GetType().GetProperty("Chip", Any)?.GetValue(chip)?.ToString();
            if (name != "NCT6683D" && name != "NCT6686D" && name != "NCT6687D" && name != "NCT6687DR") return;
            if (chip.GetType().GetField("_initialFanControlMode", Any)?.GetValue(chip) is byte[] was && s.Index < was.Length && was[s.Index] == 0)
                was[s.Index] = (byte)(1 << s.Index);
        }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }
}

/// Платы на чипах ITE: почти все Gigabyte и часть остальных.
static class Ite
{
    const BindingFlags Hidden = BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public;

    /// Библиотека возвращает в плату и режим, и скорость, которая была до нас, часто полную.
    /// Когда дальше скоростью правит сам чип или контроллер Gigabyte, это только лишний рывок:
    /// подставляем нынешнюю скорость, и плата плавно идёт к своей. Постоянную скорость из BIOS не трогаем.
    public static void SoftRestore(ISensor s)
    {
        try
        {
            var chip = Get(s.Hardware, "_superIO");
            if (chip == null || chip.GetType().Name != "IT87XX") return;
            if (!(Get(chip, "_hasExtReg") is bool ext) || !ext) return;
            if (!(Get(chip, "_initialFanPwmControl") is byte[] mode) || s.Index >= mode.Length) return;
            if (!(Get(chip, "_initialFanPwmControlExt") is byte[] pwm) || s.Index >= pwm.Length) return;
            var board = Get(chip, "_gigabyteController");
            var smart = board != null && ((Get(board, "_restoreEnabled") ?? Get(board, "_initialState")) as bool? ?? false);
            // Старший бит: скорость ведёт сам чип по своему графику.
            if (!smart && (mode[s.Index] & 0x80) == 0) return;
            pwm[s.Index] = (byte)Math.Round(Math.Max(30, Math.Min(100, s.Control.SoftwareValue)) * 2.55f);
        }
        catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }

    static object Get(object o, string field) => o.GetType().GetField(field, Hidden)?.GetValue(o);
}

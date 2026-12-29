// Помощник: читает датчики и крутит вентиляторы через LibreHardwareMonitorLib.
//
// stdout: одна JSON-строка в секунду.
// stdin:  set <id> <процент> | auto <id> | ping | quit
//
// Если stdin закрылся или основная программа молчит дольше WatchdogSeconds,
// все вентиляторы возвращаются под управление BIOS.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Text;
using System.Threading;
using LibreHardwareMonitor.Hardware;
using LibreHardwareMonitor.PawnIo;

static class Program
{
    const int WatchdogSeconds = 15;

    static readonly object Gate = new object();
    static readonly Dictionary<string, ISensor> Controls = new Dictionary<string, ISensor>();
    static readonly HashSet<string> Taken = new HashSet<string>();
    static readonly ManualResetEvent Quit = new ManualResetEvent(false);
    static int lastCommand = Environment.TickCount;

    static int Main()
    {
        Console.OutputEncoding = new UTF8Encoding(false);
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

        AppDomain.CurrentDomain.ProcessExit += (_, __) => ReleaseAll();
        new Thread(ReadCommands) { IsBackground = true }.Start();

        using var watchdog = new Timer(_ =>
        {
            if (unchecked(Environment.TickCount - lastCommand) <= WatchdogSeconds * 1000) return;
            // Опрос железа мог зависнуть вместе с блокировкой. Вентиляторы важнее: отдаём их и выходим.
            if (Monitor.TryEnter(Gate, 2000))
                try { ReleaseAll(); } finally { Monitor.Exit(Gate); }
            else Bail();
        }, null, 3000, 3000);

        try
        {
            do
            {
                string line;
                lock (Gate)
                {
                    foreach (var hw in computer.Hardware) Update(hw);
                    line = Snapshot(computer);
                }
                // Вне блокировки: если основная программа зависла и не читает stdout,
                // запись встанет, но сторож всё равно сработает.
                Emit(line);
            } while (!Quit.WaitOne(1000));
        }
        finally
        {
            lock (Gate) ReleaseAll();
            computer.Close();
        }
        return 0;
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

    static void ReadCommands()
    {
        string line;
        while ((line = Console.In.ReadLine()) != null)
        {
            var p = line.Trim().Split(' ');
            if (p[0] == "quit") break;
            lock (Gate)
            {
                lastCommand = Environment.TickCount;
                try
                {
                    if (p[0] == "auto" && p.Length == 2) Release(p[1]);
                    if (p[0] == "set" && p.Length == 3 && Controls.TryGetValue(p[1], out var s)
                        && float.TryParse(p[2], NumberStyles.Float, CultureInfo.InvariantCulture, out var v)
                        && !float.IsNaN(v))
                    {
                        var c = s.Control;
                        v = Math.Max(c.MinSoftwareValue, Math.Min(c.MaxSoftwareValue, v));
                        // Одинаковое значение библиотека в плату не пишет, а после сна плата его уже забыла.
                        if (c.ControlMode == ControlMode.Software && v == c.SoftwareValue) v += v > 50 ? -0.01f : 0.01f;
                        c.SetSoftware(v);
                        Taken.Add(p[1]);
                    }
                }
                catch (Exception e) { Console.Error.WriteLine(e.Message); }
            }
        }
        Finish();
    }

    static void Release(string id)
    {
        if (Taken.Remove(id) && Controls.TryGetValue(id, out var s)) s.Control.SetDefault();
    }

    static void ReleaseAll()
    {
        foreach (var id in Taken.ToArray())
            try { Release(id); }
            catch (Exception e) { Console.Error.WriteLine(e.Message); }
    }

    static void Update(IHardware hw)
    {
        try { hw.Update(); } catch (Exception e) { Console.Error.WriteLine(hw.Name + ": " + e.Message); }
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
                if (s.Value == null) continue;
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
            + ",\"sensors\":[" + string.Join(",", sensors) + "],\"controls\":[" + string.Join(",", controls) + "]}";
    }

    static void Emit(string line) { Console.Out.WriteLine(line); Console.Out.Flush(); }

    static string Num(float? v) => v is float f && !float.IsNaN(f) && !float.IsInfinity(f)
        ? f.ToString("0.###", CultureInfo.InvariantCulture) : "null";

    static string Str(string s)
    {
        var b = new StringBuilder("\"");
        foreach (var c in s ?? "")
            if (c == '"' || c == '\\') b.Append('\\').Append(c);
            else if (c < ' ') b.AppendFormat("\\u{0:x4}", (int)c);
            else b.Append(c);
        return b.Append('"').ToString();
    }
}

using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

// Calls the installed collectors by reflection without launching the desktop or opening its settings.
static class LegacyWeather {
    static readonly JavaScriptSerializer Json = new JavaScriptSerializer { MaxJsonLength = 524288 };
    static readonly BindingFlags Static = BindingFlags.Static | BindingFlags.Public | BindingFlags.NonPublic;

    static int Main(string[] args) {
        Console.InputEncoding = new UTF8Encoding(false);
        Console.OutputEncoding = new UTF8Encoding(false);
        try {
            string path = Environment.GetEnvironmentVariable("PRISMGLASS_BASELINE_EXE");
            Assembly app = Assembly.LoadFrom(Path.GetFullPath(path));
            if (args.Length == 2 && (args[0] == "live" || args[0] == "live-alternate")) {
                return Collect(app, path, Path.GetFullPath(args[1]), args[0] == "live-alternate");
            }
            if (args.Length > 1 || (args.Length == 1 && args[0] != "replay")) return 2;
            return Replay(app);
        } catch (Exception ex) {
            Console.Error.WriteLine(ex.GetBaseException());
            return 2;
        }
    }

    static Type AppType(Assembly app, string name) {
        return app.GetTypes().Single(type => type.Name == name);
    }

    static object FindNanchang(Assembly app) {
        Type search = AppType(app, "WeatherLocation");
        var found = (Task)search.GetMethod("Search", Static, null, new[] { typeof(string), typeof(CancellationToken) }, null)
            .Invoke(null, new object[] { "南昌", CancellationToken.None });
        found.GetAwaiter().GetResult();
        var places = (System.Collections.IEnumerable)found.GetType().GetProperty("Result").GetValue(found, null);
        return places.Cast<object>().Single(place => (string)place.GetType().GetField("GeonameId", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(place) == "1800163");
    }

    static int Collect(Assembly app, string path, string root, bool forceAlternate) {
        string cachePath = Path.Combine(root, "weather-cache.json");
        if (Directory.Exists(root) && Directory.EnumerateFileSystemEntries(root).Any())
            throw new IOException("Live baseline needs an empty capture directory.");
        Directory.CreateDirectory(root);
        var watch = System.Diagnostics.Stopwatch.StartNew();
        object place = FindNanchang(app);
        long searchMs = watch.ElapsedMilliseconds;
        Type properties = AppType(app, "WeatherLocation");
        properties.GetMethod("Save", Static).Invoke(null, new[] { root, place, null });
        Type type = AppType(app, "WeatherData");
        Func<string> collectorFile = () => "";
        object service;
        if (forceAlternate) {
            var fetch = (Func<string, Task<string>>)Delegate.CreateDelegate(typeof(Func<string, Task<string>>), type.GetMethod("Fetch", Static));
            var constructor = type.GetConstructors(BindingFlags.Instance | BindingFlags.NonPublic).Single();
            service = constructor.Invoke(new object[] { root, collectorFile, fetch, (Func<DateTime>)(() => DateTime.UtcNow),
                (Func<string, Task<string>>)(_ => Task.FromException<string>(new TaskCanceledException("injected primary timeout"))), null });
        } else {
            service = type.GetMethod("ForRoot", Static).Invoke(null, new object[] { root, collectorFile });
        }
        watch.Restart();
        type.GetMethod("Read").Invoke(service, null);
        var pending = (Task)type.GetProperty("Pending", BindingFlags.Instance | BindingFlags.NonPublic).GetValue(service, null);
        if (!pending.Wait(TimeSpan.FromSeconds(110))) throw new TimeoutException("Legacy collector did not finish within 110 seconds.");
        var view = (Dictionary<string, object>)type.GetMethod("Read").Invoke(service, null);
        object build = Json.DeserializeObject(File.ReadAllText(Path.Combine(Path.GetDirectoryName(Path.GetDirectoryName(path)), "build-info.json")));
        Console.WriteLine(Json.Serialize(new {
            checkedAtUtc = DateTime.UtcNow.ToString("o"),
            entry = forceAlternate ? "installed WeatherLocation.Search/Save, WeatherData read with injected primary timeout" :
                "installed WeatherLocation.Search/Save and WeatherData.ForRoot/Read",
            build, citySearchMs = searchMs, forecastMs = watch.ElapsedMilliseconds,
            initialCacheAbsent = true, cacheWritten = File.Exists(cachePath), weather = view
        }));
        return (bool)view["ready"] && !(bool)view["stale"] ? 0 : 1;
    }

    static int Replay(Assembly app) {
        try {
            var input = Json.Deserialize<Dictionary<string, object>>(Console.In.ReadToEnd());
            var received = new DateTimeOffset(1970, 1, 1, 0, 0, 0, TimeSpan.Zero)
                .AddMilliseconds(Convert.ToInt64(input["fetchedAt"], CultureInfo.InvariantCulture)).UtcDateTime;
            var provider = (string)input["provider"];
            if (provider != "cma" && provider != "open-meteo" && provider != "seven-timer") throw new ArgumentException("Unknown provider.");
            object place = FindNanchang(app);
            var sample = (Dictionary<string, object>)(provider == "seven-timer"
                ? AppType(app, "SevenTimerWeather").GetMethod("Parse", Static).Invoke(null, new[] { input["body"], input["daily"], place, received })
                : AppType(app, "WeatherData").GetMethod("Parse", Static).Invoke(null, new[] { input["body"], place, received, provider == "cma" }));
            var result = new SortedDictionary<string, object>(StringComparer.Ordinal);
            foreach (string key in new[] { "temp", "feelsLike", "code", "high", "isDay", "low", "location", "source",
                  "sunrise", "sunset", "timezone", "utcOffsetSeconds", "updatedAt", "validUntil", "fetchedAt", "issuedAt" }) {
                object value;
                sample.TryGetValue(key, out value);
                result[key] = value;
            }
            Console.WriteLine(Json.Serialize(result));
        } catch (Exception) {
            Console.WriteLine("{\"rejected\":true}");
        }
        return 0;
    }
}

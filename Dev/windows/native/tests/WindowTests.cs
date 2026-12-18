using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Markup;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

namespace SelfEcho
{
    internal sealed class FixtureHost : IHost
    {
        internal readonly List<string> commands = new List<string>();
        internal TaskCompletionSource<AsOf<Page>> delayed;
        internal bool failSend;

        public void Notify(string command, object args) { commands.Add(command); }
        public Task<T> Read<T>(string command, object args = null)
        {
            commands.Add(command);
            string data;
            switch (command)
            {
                case "picture": case "preview":
                    var png = new PngBitmapEncoder();
                    png.Frames.Add(BitmapFrame.Create(BitmapSource.Create(1, 2, 96, 96, PixelFormats.Bgra32, null, new byte[8], 4)));
                    using (var bytes = new MemoryStream())
                    {
                        png.Save(bytes);
                        return Task.FromResult((T)(object)Convert.ToBase64String(bytes.ToArray()));
                    }
                case "devices": data = "[{id:'pc',name:'Lab PC',online:true,isThis:true,ip:'192.0.2.12'}," +
                    "{id:'mac',name:'MacBook Pro',platform:'mac',online:true,ip:'192.0.2.17'},{id:'phone',name:'iPhone',platform:'iphone',behind:2}]"; break;
                case "activity": data = "{value:{receiving:{},sending:{},undelivered:2}}"; break;
                case "totals": data = "{folderBytes:8200000000,images:6,videos:3,pdfs:3,otherFiles:4}"; break;
                case "firewall_state": data = "{kind:'open'}"; break;
                case "messages":
                    if (delayed != null) return (Task<T>)(object)delayed.Task;
                    data = "{asOf:1,value:{messages:[" +
                        "{id:'a',from:'mac',fromName:'MacBook Pro',waitingFor:[],atMs:1800000000000,content:{kind:'text',text:'Are these the final measurements?'}}," +
                        "{id:'b',from:'mac',fromName:'MacBook Pro',waitingFor:[],atMs:1800000001000,content:{kind:'file',file:{name:'Calibration report.pdf',kind:'pdf',size:4600000,here:{kind:'yes'}}}}," +
                        "{id:'c',from:'pc',isMine:true,waitingFor:['phone'],atMs:1800000060000,content:{kind:'text',text:'Yes. Please keep the raw files too.'}}]}}"; break;
                case "send_text":
                    if (failSend) throw new InvalidOperationException("Synthetic failure");
                    return Task.FromResult(default(T));
                case "search": data = "[{id:'a',from:'mac',waitingFor:[],content:{kind:'text',text:'Chinese search 测试'}}]"; break;
                case "settings": data = "{name:'Lab PC',folder:'Fixture',fileDays:30,messageDays:365,folderLimit:20000000000,saveFiles:true,saveLimit:null}"; break;
                case "removed_files": case "ocr_languages": data = "[]"; break;
                case "launchers": data = "{edge:true,taskbar:true}"; break;
                case "start_at_login": data = "false"; break;
                case "shortcuts": data = "{preferences:{toggleWindow:null,captureScreenshot:null},captureError:null,toggleError:null}"; break;
                case "screenshot_settings": data = "{scale:'native',preset:'high',jpegQuality:92,autoOcrReceivedImages:true,autoOcrPastedImages:true,autoOcrScreenshots:true,ocrLanguage:null}"; break;
                case "expiring_count": data = "2"; break;
                default: throw new InvalidOperationException("Unexpected call to " + command);
            }
            return Task.FromResult(new JavaScriptSerializer().Deserialize<T>(data));
        }
    }

    internal sealed partial class ChatWindow
    {
        static void Check(bool ok, string test)
        {
            if (!ok) throw new Exception(test);
            Console.WriteLine("PASS " + test);
        }

        void Snapshot(string name)
        {
            UpdateLayout();
            var bitmap = new RenderTargetBitmap((int)shell.ActualWidth, (int)shell.ActualHeight, 96, 96, PixelFormats.Pbgra32);
            var surface = new DrawingVisual();
            using (var dc = surface.RenderOpen())
            {
                var rect = new Rect(0, 0, bitmap.Width, bitmap.Height);
                dc.DrawRectangle(ColorBrush("#141417"), null, rect);
                dc.DrawRectangle(new VisualBrush(shell), null, rect);
            }
            bitmap.Render(surface);
            var encoder = new PngBitmapEncoder();
            encoder.Frames.Add(BitmapFrame.Create(bitmap));
            using (var file = File.Create(name + ".png")) encoder.Save(file);
        }

        async Task Protocol()
        {
            var writes = new MemoryStream();
            var incoming = new[] {
                "{\"id\":2,\"result\":[{\"id\":\"pc\",\"name\":\"Lab PC\",\"online\":true}]}",
                "{\"event\":{\"kind\":\"core\",\"number\":8,\"event\":{\"kind\":\"expired\",\"ids\":[\"x\"]}}}",
                "{\"id\":1,\"result\":{\"asOf\":7,\"value\":{\"messages\":[],\"hasOlder\":true}}}",
                "{\"id\":3,\"result\":null}",
                "{\"id\":4,\"error\":\"Test error\"}" };
            var wire = new Host(writes, new MemoryStream(System.Text.Encoding.UTF8.GetBytes(string.Join("\n", incoming))));
            var page = wire.Read<AsOf<Page>>("messages", new { before = (string)null });
            var peers = wire.Read<Peer[]>("devices");
            var copy = wire.Read<object>("copy_text", new { text = "one\n二" });
            var failed = wire.Read<object>("send_text");
            long eventNumber = 0;
            var end = new TaskCompletionSource<bool>();
            wire.Listen(Dispatcher, packet => eventNumber = packet.@event.number, error => end.SetResult(error));
            if (await end.Task) throw new Exception("Protocol failed");
            Check(eventNumber == 8 && (await page).value.hasOlder && (await peers)[0].online, "interleaved events and replies");
            Check(await copy == null && System.Text.Encoding.UTF8.GetString(writes.ToArray()).TrimEnd().Split('\n').Length == 4,
                "UTF-8 request framing and void response");
            try { await failed; throw new Exception("Lost error"); }
            catch (InvalidOperationException error) { Check(error.Message == "Test error", "host error"); }
        }

        internal async Task Verify(FixtureHost fixtures)
        {
            await Protocol();
            Receive(new Packet { kind = "start", phase = new Change { kind = "ready" } });
            await System.Windows.Threading.Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
            Check(messages.Count == 3 && filters.Children.Count == 5 && contacts.Children.Count == 5, "native conversation");
            Snapshot("window");
            Width = MinWidth; Height = MinHeight;
            await System.Windows.Threading.Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
            Snapshot("compact");
            Check(editor.ActualWidth > 140 && scroll.ViewportHeight > 100 && filters.ActualHeight < 48, "minimum layout");
            editor.Text = "everyone";
            Navigate("mac", "everything", true);
            Check(editor.Text == "", "separate draft");
            editor.Text = "peer";
            fixtures.failSend = true;
            try { await Send(); } catch (InvalidOperationException) { }
            Check(editor.Text == "peer" && !editor.IsReadOnly, "failed draft");
            fixtures.failSend = false;
            await Send();
            Navigate(null, "everything", true);
            Check(editor.Text == "everyone", "other draft preserved");
            search.Text = "测试";
            await Task.Delay(300);
            Check(messages.Count == 1 && messages[0].content.text.Contains("测试"), "Unicode search");
            search.Clear();
            Check(messages.Count == 3 && editor.Text == "everyone", "return to conversation");
            var photo = new JavaScriptSerializer().Deserialize<Message>(
                "{id:'a',content:{kind:'file',file:{kind:'image',name:'Portrait',image:{},here:{kind:'yes',path:'a.png'}}}}");
            var sample = await Preview(photo.id);
            Check(sample.PixelWidth == 1 && sample.PixelHeight == 2, "preview preserves dimensions");
            await View(photo);
            Check(viewer != null && fixtures.commands.Contains("picture"), "viewer requests image by message");
            var pending = fixtures.delayed = new TaskCompletionSource<AsOf<Page>>();
            var read = Load(false);
            fixtures.delayed = null;
            MessagesChanged(new Change { kind = "expired", ids = new[] { "a" } }, 1);
            Check(!messages.Any(m => m.id == "a") && viewer == null && !previews.ContainsKey("a"), "immediate expiry including viewer");
            Navigate("phone", "everything", true);
            pending.SetResult(new AsOf<Page> { value = new Page { messages = new Message[0] } });
            await read;
            Check(messages.Count == 3, "ignore obsolete read");
            await ShowSettings();
            await System.Windows.Threading.Dispatcher.Yield(DispatcherPriority.ApplicationIdle);
            Check(fixtures.commands.Contains("ocr_languages"), "settings controls");
            settings.Close();
            Check(PairWindow.Digits("０ １２３４５").Length == 6, "normalized digits");
            foreach (var invalid in new[] { "1", "letters", "1234567" })
            {
                try { PairWindow.Digits(invalid); throw new Exception("accepted invalid digits"); }
                catch (InvalidOperationException) { }
            }
            Check(true, "refuse invalid input");
            Close();
        }
    }

    internal static class WindowTests
    {
        [STAThread]
        static int Main()
        {
            var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            using (var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("Glass.xaml"))
                app.Resources = (ResourceDictionary)XamlReader.Load(stream);
            var fixture = new FixtureHost();
            var window = new ChatWindow(fixture);
            app.Dispatcher.BeginInvoke(new Action(async () =>
            {
                try { await window.Verify(fixture); app.Shutdown(); }
                catch (Exception e) { Console.Error.WriteLine(e); app.Shutdown(1); }
            }));
            return app.Run();
        }
    }
}

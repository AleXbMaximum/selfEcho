using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace SelfEcho
{
    internal sealed class SettingsWindow : GlassWindow
    {
        readonly IHost host;
        readonly StackPanel form = new StackPanel { Margin = new Thickness(16) };
        readonly StackPanel removed = new StackPanel();
        readonly TextBlock savedAt = Label("", 13, true);
        readonly StackPanel keys = new StackPanel();
        readonly Dictionary<string, Func<object>> edits = new Dictionary<string, Func<object>>();
        Dictionary<string, object> shortcuts;
        string recording;
        int removedRevision;

        public SettingsWindow(IHost host)
        {
            this.host = host;
            Title = "Settings"; Width = 620; Height = 680; MinWidth = 500; MinHeight = 420;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            var root = new DockPanel();
            DockTo(root, Surface(Row(ActionButton("Quit selfEcho", () => Call("quit")),
                ActionButton("Done", () => { Close(); return Task.CompletedTask; }, "Accent"), savedAt), true), Dock.Bottom);
            root.Children.Add(new ScrollViewer { Content = form, VerticalScrollBarVisibility = ScrollBarVisibility.Auto });
            Content = root;
            Loaded += delegate { Run(LoadPreferences); };
            PreviewKeyDown += Record;
            Deactivated += delegate { if (recording != null) Run(StopRecording); };
        }

        Task Call(string name, object args = null) { return host.Read<object>(name, args); }
        Task<Dictionary<string, object>> Read(string name) { return host.Read<Dictionary<string, object>>(name); }

        void Header(string text)
        {
            var title = Label(text, 17);
            title.Margin = new Thickness(6, 18, 6, 6);
            title.FontWeight = FontWeights.SemiBold;
            form.Children.Add(title);
        }

        void Field(string name, FrameworkElement control)
        {
            var row = new DockPanel();
            DockTo(row, control, Dock.Right);
            row.Children.Add(Label(name));
            form.Children.Add(row);
            System.Windows.Automation.AutomationProperties.SetName(control, name);
        }

        CheckBox Toggle(string name, bool value)
        {
            var box = new CheckBox { Content = name, IsChecked = value };
            form.Children.Add(box);
            return box;
        }

        ComboBox Choice(string label, object selected, IEnumerable<KeyValuePair<string, object>> choices)
        {
            var box = new ComboBox();
            foreach (var option in choices)
            {
                var item = new ComboBoxItem { Content = option.Key, Tag = option.Value };
                box.Items.Add(item);
                if (Equals(selected, item.Tag)) box.SelectedItem = item;
            }
            if (box.SelectedIndex < 0)
            {
                var current = new ComboBoxItem { Content = selected + " (current)", Tag = selected };
                box.Items.Add(current);
                box.SelectedItem = current;
            }
            Field(label, box);
            return box;
        }

        static object Value(ComboBox box) { return ((ComboBoxItem)box.SelectedItem).Tag; }

        ComboBox Limit(Dictionary<string, object> settings, string key, string label, int[] options, long unit, string suffix, string none)
        {
            var choices = options.ToDictionary(i => i + suffix, i => (object)(i * unit));
            choices.Add(none, null);
            object selected = settings[key] == null ? null : (object)Convert.ToInt64(settings[key]);
            var box = Choice(label, selected, choices);
            edits.Add(key, () => Value(box));
            return box;
        }

        async Task LoadPreferences()
        {
            var settings = await Read("settings");
            Header("This device");
            var name = new TextBox { Text = (string)settings["name"], MinWidth = 210, MaxWidth = 280 };
            Field("Device name", name);
            var folder = new TextBox { Text = (string)settings["folder"], IsReadOnly = true, MaxWidth = 310 };
            Field("Receive files in", folder);
            form.Children.Add(ActionButton("Choose folder…", async () =>
            {
                var next = await host.Read<string>("pick_folder");
                if (next != null) folder.Text = next;
            }));
            var save = Toggle("Save images and files automatically", (bool)settings["saveFiles"]);
            Limit(settings, "saveLimit", "Save automatically up to", new[] { 100, 500, 1000, 5000 }, 1000000, " MB", "Any size");
            Header("Cleanup");
            Limit(settings, "fileDays", "Remove received files after", new[] { 7, 14, 30, 60, 90 }, 1, " days", "Never");
            Limit(settings, "folderLimit", "Folder limit", new[] { 5, 10, 20, 50, 100 }, 1000000000, " GB", "No limit");
            var history = Limit(settings, "messageDays", "Keep history on all devices for", new[] { 30, 90, 180, 365, 730 }, 1, " days", "Forever");
            const string expiryNote = "Expired messages cannot be restored. Kept messages stay.";
            var preview = Label(expiryNote, 13, true);
            form.Children.Add(preview);
            int revision = 0;
            history.SelectionChanged += delegate
            {
                int request = ++revision;
                preview.Text = expiryNote;
                var selected = Value(history);
                if (selected == null) return;
                long days = Convert.ToInt64(selected);
                if (settings["messageDays"] != null && days >= Convert.ToInt64(settings["messageDays"])) return;
                Run(async () =>
                {
                    long count = await host.Read<long>("expiring_count", new { days });
                    if (request == revision)
                        preview.Text = count + (count == 1 ? " message" : " messages") + " would expire here. " + expiryNote;
                });
            };
            edits.Add("name", () => name.Text.Trim());
            edits.Add("folder", () => folder.Text);
            edits.Add("saveFiles", () => save.IsChecked == true);
            form.Children.Add(ActionButton("Save device and cleanup settings", async () =>
            {
                var next = edits.ToDictionary(x => x.Key, x => x.Value());
                await Call("change_settings", new { settings = next });
                settings = next;
                revision++;
                preview.Text = expiryNote;
                Saved();
            }, "Accent"));
            Header("Recently removed");
            form.Children.Add(removed);
            RefreshRemoved();
            Header("Windows");
            var locations = await Read("launchers");
            var taskbar = Toggle("Show on taskbar", (bool)locations["taskbar"]);
            var edge = Toggle("Show on screen edge", (bool)locations["edge"]);
            form.Children.Add(ActionButton("Save shortcuts to selfEcho", async () =>
            {
                await Call("set_launchers", new { locations = new { taskbar = taskbar.IsChecked == true, edge = edge.IsChecked == true } });
                Saved();
            }));
            var login = Toggle("Start when I sign in", await host.Read<bool>("start_at_login"));
            login.Click += delegate { Run(async () =>
            {
                bool on = login.IsChecked == true;
                login.IsEnabled = false;
                try { await Call("set_start_at_login", new { on }); }
                catch { login.IsChecked = !on; throw; }
                finally { login.IsEnabled = true; }
            }); };
            Header("Keyboard shortcuts");
            form.Children.Add(keys);
            Shortcuts(await Read("shortcuts"));
            await Screenshots();
        }

        void Saved() { savedAt.Text = "Last saved " + DateTime.Now.ToString("T"); }

        public void RefreshRemoved()
        {
            int request = ++removedRevision;
            Run(async () =>
            {
                var files = await host.Read<Attachment[]>("removed_files");
                if (request != removedRevision) return;
                removed.Children.Clear();
                if (files.Length == 0) removed.Children.Add(Label("No files to put back", 13, true));
                foreach (var f in files)
                {
                    var row = new DockPanel();
                    DockTo(row, ActionButton("Put back", () => Call("put_back", new { hash = f.hash })), Dock.Right);
                    row.Children.Add(Label(f.name + " · Until " + ChatWindow.Local(f.deletesAtMs).ToString("g"), 13));
                    removed.Children.Add(row);
                }
            });
        }

        async Task Screenshots()
        {
            var settings = await Read("screenshot_settings");
            Header("Screenshots & OCR");
            var scale = Choice("Resolution", settings["scale"], new Dictionary<string, object> {
                { "Native pixels", "native" }, { "Logical size (1×)", "logical1x" } });
            var preset = Choice("Quality", settings["preset"], new Dictionary<string, object> {
                { "Lossless PNG", "lossless" }, { "High", "high" }, { "Balanced", "balanced" },
                { "Compact", "compact" }, { "Custom JPEG", "custom" } });
            var quality = new TextBox { Text = settings["jpegQuality"].ToString(), Width = 100 };
            Field("Custom JPEG quality (%)", quality);
            var screenshot = Toggle("Recognize text in screenshots", (bool)settings["autoOcrScreenshots"]);
            var pasted = Toggle("Recognize text in pasted images", (bool)settings["autoOcrPastedImages"]);
            var received = Toggle("Recognize text in received images", (bool)settings["autoOcrReceivedImages"]);
            var languages = new Dictionary<string, object> { { "Automatic", null } };
            foreach (var lang in await host.Read<Dictionary<string, string>[]>("ocr_languages"))
                languages.Add(lang["name"] + " (" + lang["tag"] + ")", lang["tag"]);
            if (settings["ocrLanguage"] != null && !languages.ContainsValue(settings["ocrLanguage"]))
                languages.Add(settings["ocrLanguage"] + " (not installed)", settings["ocrLanguage"]);
            var language = Choice("Windows OCR language", settings["ocrLanguage"], languages);
            form.Children.Add(ActionButton("Save screenshots and OCR", async () =>
            {
                int jpeg;
                if (!int.TryParse(quality.Text, out jpeg)) throw new InvalidOperationException("Enter a whole JPEG quality percentage.");
                await Call("set_screenshot_settings", new { settings = new {
                    scale = Value(scale), preset = Value(preset), jpegQuality = jpeg, ocrLanguage = Value(language),
                    autoOcrScreenshots = screenshot.IsChecked == true, autoOcrPastedImages = pasted.IsChecked == true,
                    autoOcrReceivedImages = received.IsChecked == true } });
                Saved();
            }, "Accent"));
        }

        void Shortcuts(Dictionary<string, object> state)
        {
            shortcuts = (Dictionary<string, object>)state["preferences"];
            keys.Children.Clear();
            foreach (var key in new[] { "toggleWindow", "captureScreenshot" })
            {
                var row = new DockPanel();
                DockTo(row, ActionButton("Clear", () => SaveKey(key, null)), Dock.Right);
                var change = ActionButton(Describe(shortcuts[key]), async () =>
                {
                    await Call("set_recording_shortcut", new { recording = true });
                    if (!IsActive) { await StopRecording(); return; }
                    recording = key;
                    ShowKeys();
                });
                DockTo(row, change, Dock.Right);
                row.Children.Add(Label(key == "toggleWindow" ? "Show or minimize" : "Capture screenshot"));
                keys.Children.Add(row);
            }
            foreach (var key in new[] { "toggleError", "captureError" })
                if (state[key] != null) keys.Children.Add(Label((string)state[key]));
        }

        void ShowKeys()
        {
            keys.Children.Clear();
            keys.Children.Add(Label("Press a shortcut, or Escape to cancel."));
        }

        static string Describe(object value)
        {
            if (value == null) return "Not set";
            var key = (Dictionary<string, object>)value;
            var parts = new List<string>();
            foreach (string modifier in new[] { "ctrl", "alt", "shift", "win" })
                if ((bool)key[modifier]) parts.Add(modifier);
            parts.Add(KeyInterop.KeyFromVirtualKey(Convert.ToInt32(key["vk"])).ToString());
            return string.Join(" + ", parts);
        }

        async Task StopRecording()
        {
            recording = null;
            await Call("set_recording_shortcut", new { recording = false });
            if (IsVisible) Shortcuts(await Read("shortcuts"));
        }

        async Task SaveKey(string name, object key)
        {
            var preferences = new Dictionary<string, object>(shortcuts);
            preferences[name] = key;
            recording = null;
            try { Shortcuts(await host.Read<Dictionary<string, object>>("set_shortcuts", new { preferences })); }
            catch { Run(StopRecording); throw; }
        }

        void Record(object sender, KeyEventArgs e)
        {
            if (recording == null) return;
            e.Handled = true;
            var key = e.Key == Key.System ? e.SystemKey : e.Key;
            if (key == Key.Escape) { Run(StopRecording); return; }
            if (key >= Key.LeftShift && key <= Key.RightAlt || key == Key.LWin || key == Key.RWin) return;
            var modifiers = Keyboard.Modifiers;
            Run(() => SaveKey(recording, new {
                vk = KeyInterop.VirtualKeyFromKey(key), ctrl = modifiers.HasFlag(ModifierKeys.Control),
                alt = modifiers.HasFlag(ModifierKeys.Alt), shift = modifiers.HasFlag(ModifierKeys.Shift),
                win = modifiers.HasFlag(ModifierKeys.Windows) }));
        }
    }
}

using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;

namespace SelfEcho
{
    internal sealed partial class ChatWindow : GlassWindow
    {
        readonly IHost host;
        readonly DockPanel shell = new DockPanel();
        readonly StackPanel contacts = new StackPanel();
        readonly StackPanel notices = new StackPanel();
        readonly TextBlock status = Label("Starting…", 13, true);
        readonly TextBlock title = Label("Everyone", 17);
        readonly TextBox search = new TextBox();
        readonly TextBox editor = new TextBox { AcceptsReturn = true, TextWrapping = TextWrapping.Wrap,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto, MaxHeight = 140, MinHeight = 38 };
        readonly WrapPanel filters = new WrapPanel();
        readonly WrapPanel selection = new WrapPanel();
        readonly StackPanel entries = new StackPanel { VerticalAlignment = VerticalAlignment.Bottom };
        readonly ScrollViewer scroll = new ScrollViewer { VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
        readonly Dictionary<string, string> drafts = new Dictionary<string, string>();
        readonly HashSet<string> sending = new HashSet<string>();
        readonly string[] filterNames = { "All", "Images", "Videos", "PDFs", "Other files" };
        readonly string[] filterKeys = { "everything", "images", "videos", "pdfs", "otherFiles" };
        readonly Button pause, folder, latest, send;
        readonly Border composer;
        readonly TextBlock prompt;
        string peer, filter = "everything";
        bool ready, paused, switching, compact;
        int deviceRevision, totalsRevision;
        long activityNumber;
        Activity currentActivity;
        Peer[] devices = new Peer[0];
        Dictionary<string, long> totals;
        SettingsWindow settings;
        PairWindow pairing;
        FrameworkElement firewall;

        internal ChatWindow(IHost host)
        {
            this.host = host;
            Width = 1000; Height = 720; MinWidth = 760; MinHeight = 500;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            Title = "selfEcho";
            Content = Label("Starting selfEcho…", 18);
            SourceInitialized += delegate { host.Notify("handle", new { hwnd = new WindowInteropHelper(this).Handle.ToInt64() }); };
            Activated += delegate { host.Notify("focus", new { active = true }); };
            Deactivated += delegate { host.Notify("focus", new { active = false }); };
            Closing += delegate
            {
                var frame = RestoreBounds;
                if (!frame.IsEmpty) host.Notify("bounds", new { bounds = new {
                    left = frame.Left, top = frame.Top, width = frame.Width, height = frame.Height } });
            };

            var top = new DockPanel();
            title.FontWeight = FontWeights.SemiBold;
            title.MaxWidth = 205;
            title.TextWrapping = TextWrapping.NoWrap;
            title.TextTrimming = TextTrimming.CharacterEllipsis;
            DockTo(top, title, Dock.Left);
            DockTo(top, ActionButton("Settings", ShowSettings), Dock.Right);
            var find = Field(search, Label("Search messages, files or OCR", 13, true));
            find.Width = 224;
            DockTo(top, find, Dock.Right);
            status.TextWrapping = TextWrapping.NoWrap;
            status.TextTrimming = TextTrimming.CharacterEllipsis;
            top.Children.Add(status);
            DockTo(shell, Surface(top), Dock.Top);
            DockTo(shell, new ScrollViewer { Content = notices, MaxHeight = 110, VerticalScrollBarVisibility = ScrollBarVisibility.Auto }, Dock.Top);
            var side = new DockPanel { Width = 218, LastChildFill = true };
            side.SetResourceReference(BackgroundProperty, "Panel");
            var actions = new StackPanel();
            pause = ActionButton("Pause", Pause);
            actions.Children.Add(pause);
            actions.Children.Add(ActionButton("+   Add a device", ShowPairing));
            DockTo(side, Surface(actions, true), Dock.Bottom);
            contacts.Margin = new Thickness(7, 9, 7, 9);
            side.Children.Add(new ScrollViewer { Content = contacts, VerticalScrollBarVisibility = ScrollBarVisibility.Auto });
            DockTo(shell, side, Dock.Left);

            var chat = new DockPanel();
            var strip = new DockPanel();
            strip.SizeChanged += delegate
            {
                bool narrow = strip.ActualWidth < 600;
                if (narrow == compact) return;
                compact = narrow;
                Filters();
            };
            folder = ActionButton("Open folder", () => Call("open_folder"));
            folder.ToolTip = "Open the selfEcho folder";
            DockTo(strip, folder, Dock.Right);
            strip.Children.Add(filters);
            DockTo(chat, Surface(strip), Dock.Top);
            var bottom = new DockPanel();
            DockTo(bottom, selection, Dock.Top);
            var attach = ActionButton("Attach", Attach);
            attach.ToolTip = "Send files (Ctrl+O)";
            DockTo(bottom, attach, Dock.Left);
            DockTo(bottom, ActionButton("Capture", () => Call("capture_screenshot")), Dock.Left);
            send = Pill("Send  ↑", "Accent");
            send.Click += delegate { Run(Send); };
            DockTo(bottom, send, Dock.Right);
            prompt = Label("Message everyone", 14, true);
            bottom.Children.Add(Field(editor, prompt));
            composer = Surface(bottom, true);
            DockTo(chat, composer, Dock.Bottom);
            scroll.Content = entries;
            latest = ActionButton("↓  Latest", () => { scroll.ScrollToEnd(); return Task.CompletedTask; }, "Accent");
            latest.HorizontalAlignment = HorizontalAlignment.Right;
            latest.VerticalAlignment = VerticalAlignment.Bottom;
            latest.Margin = new Thickness(20);
            latest.Visibility = Visibility.Collapsed;
            scroll.ScrollChanged += delegate
            {
                latest.Visibility = search.Text == "" && scroll.ScrollableHeight - scroll.VerticalOffset > 45
                    ? Visibility.Visible : Visibility.Collapsed;
            };
            var stage = new Grid { Background = Brushes.Transparent };
            stage.Children.Add(scroll);
            stage.Children.Add(latest);
            DropTarget(stage, () => peer, false);
            chat.Children.Add(stage);
            shell.Children.Add(chat);
            search.TextChanged += delegate
            {
                if (!switching) Navigate(peer, filter, false);
            };
            editor.TextChanged += delegate
            {
                if (!switching) drafts[peer ?? ""] = editor.Text;
                UpdateSend();
            };
            editor.PreviewKeyDown += (sender, e) =>
            {
                if (e.Key != Key.Enter || Keyboard.Modifiers.HasFlag(ModifierKeys.Shift)) return;
                e.Handled = true;
                if (!e.IsRepeat) Run(Send);
            };
            // TextBox's default Paste command rejects bitmaps before a Pasting event is raised.
            editor.PreviewKeyDown += (sender, e) =>
            {
                if (e.Key == Key.V && Keyboard.Modifiers == ModifierKeys.Control)
                    e.Handled = PasteAttachment();
            };
            DataObject.AddPastingHandler(editor, (sender, e) =>
            {
                if (PasteAttachment()) e.CancelCommand();
            });
            PreviewKeyDown += Keys;
            UpdateSend();
        }

        static Grid Field(TextBox box, TextBlock hint)
        {
            var grid = new Grid();
            hint.Margin = new Thickness(17, 0, 12, 0);
            hint.IsHitTestVisible = false;
            hint.TextWrapping = TextWrapping.NoWrap;
            hint.TextTrimming = TextTrimming.CharacterEllipsis;
            AutomationProperties.SetName(box, hint.Text);
            box.TextChanged += delegate { hint.Visibility = box.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed; };
            grid.Children.Add(box);
            grid.Children.Add(hint);
            return grid;
        }

        internal void Receive(Packet packet)
        {
            switch (packet.kind)
            {
                case "start":
                    var b = packet.bounds;
                    if (b != null && new Rect(SystemParameters.VirtualScreenLeft, SystemParameters.VirtualScreenTop,
                            SystemParameters.VirtualScreenWidth, SystemParameters.VirtualScreenHeight)
                            .Contains(new Point(b.left + 16, b.top + 16)))
                    {
                        WindowStartupLocation = WindowStartupLocation.Manual;
                        Left = b.left; Top = b.top; Width = b.width; Height = b.height;
                    }
                    Show();
                    Change(packet.phase);
                    return;
                case "taskbar": ShowInTaskbar = packet.enabled; return;
                case "show":
                    if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;
                    Activate();
                    return;
                case "minimize": WindowState = WindowState.Minimized; return;
            }
            if (packet.@event != null) Change(packet.@event);
        }

        void Change(Change change)
        {
            switch (change.kind)
            {
                case "failed": Content = Label(change.text, 16); break;
                case "ready":
                    if (ready) return;
                    ready = true;
                    Content = shell;
                    paused = change.paused;
                    pause.Content = paused ? "Resume" : "Pause";
                    Run(Devices);
                    Run(Totals);
                    Run(CheckFirewall);
                    Run(async () =>
                    {
                        var value = await host.Read<AsOf<Activity>>("activity");
                        if (value.asOf >= activityNumber) ActivityChanged(value.value, value.asOf);
                    });
                    Navigate(null, "everything", true);
                    break;
                case "go": if (ready) Navigate(null, "everything", true); break;
                case "problem": Report(change.text); break;
                case "ocrStatus":
                    if (change.running) recognizing.Add(change.id); else recognizing.Remove(change.id);
                    if (change.error != null) Report(change.error);
                    if (ready) Render(false);
                    break;
                case "core":
                    var e = change.@event;
                    if (pairing != null) pairing.Change(e);
                    switch (e.kind)
                    {
                        case "devices": if (ready) Run(Devices); break;
                        case "totals":
                            if (ready) Run(Totals);
                            if (settings != null) settings.RefreshRemoved();
                            break;
                        case "activity": ActivityChanged(e.activity, change.number); break;
                        case "problem": Report(e.text); break;
                        case "progress": Progress(e); break;
                        case "added": case "changed": case "expired":
                            if (ready) MessagesChanged(e, change.number);
                            break;
                    }
                    break;
            }
        }

        protected override void Report(string text)
        {
            var line = new DockPanel();
            var item = Surface(line);
            DockTo(line, ActionButton("Dismiss", () => { notices.Children.Remove(item); return Task.CompletedTask; }), Dock.Right);
            line.Children.Add(Label(text));
            notices.Children.Add(item);
        }

        Task Call(string command, object args = null) { return host.Read<object>(command, args); }

        async Task CheckFirewall()
        {
            var state = await host.Read<Firewall>("firewall_state");
            if (firewall != null) notices.Children.Remove(firewall);
            if (state.kind == "open") return;
            var panel = new DockPanel();
            if (state.fix == "allow") DockTo(panel, ActionButton("Allow", async () =>
            {
                await Call("allow_firewall");
                await CheckFirewall();
            }), Dock.Right);
            DockTo(panel, ActionButton("Check again", CheckFirewall), Dock.Right);
            DockTo(panel, ActionButton("Dismiss", () => { notices.Children.Remove(firewall); return Task.CompletedTask; }), Dock.Right);
            panel.Children.Add(Label(state.text));
            firewall = Surface(panel);
            notices.Children.Add(firewall);
        }

        async Task Devices()
        {
            int revision = ++deviceRevision;
            var next = await host.Read<Peer[]>("devices");
            if (revision != deviceRevision) return;
            devices = next;
            if (peer != null && devices.All(d => d.id != peer || d.isThis)) Navigate(null, filter, true);
            else { ShowContacts(); Render(false); }
        }

        void ShowContacts()
        {
            contacts.Children.Clear();
            contacts.Children.Add(Contact(null));
            contacts.Children.Add(Label("Devices  " + devices.Length, 13, true));
            foreach (var d in devices) contacts.Children.Add(Contact(d));
            var current = devices.FirstOrDefault(d => d.id == peer);
            title.Text = search.Text != "" ? "Search" : current == null ? "Everyone" : current.name;
            title.ToolTip = current == null ? title.Text : current.Identity;
            prompt.Text = "Message " + (current == null ? "everyone" : current.name);
            AutomationProperties.SetName(editor, prompt.Text);
        }

        FrameworkElement Contact(Peer d)
        {
            string id = d == null ? null : d.id;
            var panel = new StackPanel();
            var name = Label(d == null ? "Everyone" : d.name);
            name.FontWeight = FontWeights.SemiBold;
            var heading = new DockPanel();
            var glyph = Label(d == null ? "\uE8F2" : d.platform == "iphone" ? "\uE8EA" :
                d.platform == "mac" ? "\uE7F8" : "\uE7F4", 16);
            glyph.FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");
            DockTo(heading, glyph, Dock.Left);
            if (d != null && !SystemParameters.HighContrast)
            {
                var indicator = new System.Windows.Shapes.Ellipse { Width = 7, Height = 7, Margin = new Thickness(3),
                    Fill = ColorBrush(d.online || d.isThis ? "#50D790" : d.behind > 0 ? "#FFBA56" : "#C4C4CE") };
                DockTo(heading, indicator, Dock.Right);
            }
            heading.Children.Add(name);
            panel.Children.Add(heading);
            if (d != null)
            {
                string line = d.isThis ? "This device" : d.online ? "Online" : d.lastSeenMs.HasValue
                    ? "Away since " + Local(d.lastSeenMs.Value).ToString("g") : "Not connected yet";
                if (d.behind > 0) line = (d.online ? "Online" : "Away") + " · " + d.behind + " to catch up";
                panel.Children.Add(Label(line, 12, true));
                if (d.ip != null) panel.Children.Add(Label((d.online || d.isThis ? "" : "Last IP  ") + d.ip, 12, true));
                if (d.isThis) { panel.Margin = new Thickness(12, 8, 6, 8); return panel; }
            }
            bool selected = id == peer && search.Text == "";
            var button = ActionButton(d == null ? "Everyone" : d.name, () =>
            {
                Navigate(id, filter, true);
                return Task.CompletedTask;
            }, selected ? "Selected" : "Panel");
            button.Content = panel;
            button.HorizontalContentAlignment = HorizontalAlignment.Stretch;
            button.Padding = new Thickness(8);
            button.FontWeight = FontWeights.Normal;
            if (selected) button.SetResourceReference(BorderBrushProperty, "Ink");
            if (d != null)
            {
                var menu = new ContextMenu();
                if (d.ip != null) menu.Items.Add(Item(d.online ? "Copy IP address" : "Copy last IP address",
                    () => Call("copy_text", new { text = d.ip })));
                menu.Items.Add(Item("Copy device ID", () => Call("copy_text", new { text = id })));
                var remove = Item("Remove " + d.Identity + " from group", () => Call("remove_device", new { id }));
                remove.ToolTip = "Stop syncing this device. Existing messages and files stay.";
                menu.Items.Add(remove);
                button.ContextMenu = menu;
                button.ToolTip = d.Identity + "\nRight-click to manage";
            }
            DropTarget(button, () => id, true);
            return button;
        }

        async Task Totals()
        {
            int revision = ++totalsRevision;
            var next = await host.Read<Dictionary<string, long>>("totals");
            if (revision != totalsRevision) return;
            totals = next;
            folder.ToolTip = "Open folder · " + Size(totals["folderBytes"]);
            Filters();
        }

        void Filters()
        {
            filters.Children.Clear();
            if (totals != null) folder.Content = compact ? "Folder" : "Folder  " + Size(totals["folderBytes"]);
            if (search.Text != "") { filters.Children.Add(Label("All conversations", 13, true)); return; }
            for (int i = 0; i < filterKeys.Length; i++)
            {
                string key = filterKeys[i];
                string text = filterNames[i];
                if (!compact && peer == null && totals != null && i != 0) text += "  " + totals[key];
                var button = ActionButton(text, () => { Navigate(peer, key, true); return Task.CompletedTask; },
                    key == filter ? "Selected" : "Pill");
                button.Padding = new Thickness(compact ? 7 : 10, 4, compact ? 7 : 10, 4);
                if (compact && peer == null && totals != null && i != 0) button.ToolTip = text + "  " + totals[key];
                if (key == filter) button.SetResourceReference(BorderBrushProperty, "Ink");
                filters.Children.Add(button);
            }
        }

        void ActivityChanged(Activity state, long number)
        {
            if (number < activityNumber) return;
            currentActivity = state;
            activityNumber = number;
            var parts = new List<string>();
            if (paused) parts.Add("Paused");
            if (state.receiving.files > 0) parts.Add("Receiving " + FlowText(state.receiving));
            if (state.sending.files > 0) parts.Add("Sending " + FlowText(state.sending));
            if (state.undelivered > 0) parts.Add(state.undelivered + " waiting for delivery");
            status.Text = parts.Count > 0 ? string.Join("  ·  ", parts) : "Up to date";
            status.ToolTip = status.Text;
            pause.Content = paused ? "Resume" : "Pause";
        }

        static string FlowText(Flow flow) { return Size(flow.doneBytes) + " of " + Size(flow.totalBytes); }
        static string Size(long size)
        {
            string[] units = { "B", "KB", "MB", "GB", "TB" };
            double value = size; int index = 0;
            while (value >= 1000 && index < units.Length - 1) { value /= 1000; index++; }
            return value.ToString("0.#") + " " + units[index];
        }

        async Task Pause()
        {
            paused = await host.Read<bool>("set_paused", new { paused = !paused });
            if (currentActivity != null) ActivityChanged(currentActivity, activityNumber);
            pause.Content = paused ? "Resume" : "Pause";
        }

        void UpdateSend()
        {
            editor.IsReadOnly = sending.Contains(peer ?? "");
            send.IsEnabled = !editor.IsReadOnly && !string.IsNullOrWhiteSpace(editor.Text);
        }

        async Task Send()
        {
            string key = peer ?? "", text = editor.Text.Trim();
            if (text == "" || !sending.Add(key)) return;
            UpdateSend();
            try
            {
                await Call("send_text", new { text, to = peer });
                drafts.Remove(key);
                if ((peer ?? "") == key) editor.Clear();
            }
            finally { sending.Remove(key); UpdateSend(); }
        }

        bool PasteAttachment()
        {
            if (!Clipboard.ContainsFileDropList() && !Clipboard.ContainsImage() && !Clipboard.ContainsData("PNG")) return false;
            Run(() => Call("send_clipboard", new { to = peer }));
            return true;
        }

        async Task Attach()
        {
            string to = peer;
            var paths = await host.Read<string[]>("pick_files", new { to });
            if (paths.Length > 0) await Call("send_files", new { paths, to });
        }

        void Keys(object sender, KeyEventArgs e)
        {
            if (!ready) return;
            bool ctrl = Keyboard.Modifiers == ModifierKeys.Control;
            if (ctrl && e.Key == Key.F) { search.Focus(); search.SelectAll(); }
            else if (ctrl && e.Key == Key.O) Run(Attach);
            else if (ctrl && e.Key == Key.OemComma) Run(ShowSettings);
            else if (ctrl && e.Key == Key.End && !editor.IsKeyboardFocused) scroll.ScrollToEnd();
            else if (ctrl && e.Key >= Key.D1 && e.Key <= Key.D5) Navigate(peer, filterKeys[e.Key - Key.D1], true);
            else if (e.Key == Key.Escape && chosen.Count > 0) { chosen.Clear(); Render(false); }
            else if (e.Key == Key.Escape && search.Text != "") { search.Clear(); editor.Focus(); }
            else if (ctrl && e.Key == Key.C && chosen.Count > 0 &&
                !(Keyboard.FocusedElement is TextBox && ((TextBox)Keyboard.FocusedElement).SelectionLength > 0))
                Run(() => CopySelected(Selected()));
            else return;
            e.Handled = true;
        }

        Task ShowSettings()
        {
            if (settings == null)
            {
                settings = new SettingsWindow(host) { Owner = this };
                settings.Closed += delegate { settings = null; };
                settings.Show();
            }
            else settings.Activate();
            return Task.CompletedTask;
        }

        Task ShowPairing()
        {
            if (pairing == null)
            {
                pairing = new PairWindow(host) { Owner = this };
                pairing.Closed += delegate { pairing = null; };
                pairing.Show();
            }
            else pairing.Activate();
            return Task.CompletedTask;
        }
    }
}

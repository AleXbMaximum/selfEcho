using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace SelfEcho
{
    internal sealed partial class ChatWindow
    {
        readonly Dictionary<string, Task<BitmapSource>> previews = new Dictionary<string, Task<BitmapSource>>();

        static TextBox Selectable(string text)
        {
            return new TextBox { Text = text, IsReadOnly = true, IsReadOnlyCaretVisible = true,
                TextWrapping = TextWrapping.Wrap, BorderThickness = new Thickness(0), Padding = new Thickness(3),
                Background = Brushes.Transparent, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled };
        }

        void FileContent(StackPanel panel, Message message)
        {
            var file = message.content.file;
            var name = Label(file.name);
            name.FontWeight = FontWeights.SemiBold;
            panel.Children.Add(name);
            if (file.image != null || file.video != null)
            {
                var preview = new Image { MaxWidth = 310, MaxHeight = 210, Stretch = Stretch.Uniform,
                    Cursor = System.Windows.Input.Cursors.Hand, ToolTip = "Preview " + file.name };
                preview.MouseLeftButtonUp += delegate { Run(() => View(message)); };
                panel.Children.Add(preview);
                Run(async () =>
                {
                    preview.Source = await Preview(message.id);
                    if (scroll.ScrollableHeight - scroll.VerticalOffset < 45 && search.Text == "") scroll.ScrollToEnd();
                });
            }
            var line = Label(FileStatus(file), 12, true);
            if (file.here.kind == "arriving") transfers[message.id] = line;
            panel.Children.Add(line);
            var actions = new WrapPanel();
            if (file.here.kind == "yes")
            {
                if (file.kind == "image" || file.kind == "video")
                    actions.Children.Add(ActionButton(file.kind == "image" ? "View" : "Play", () => View(message)));
                else actions.Children.Add(ActionButton("Open", () => Call("open_file", new { message = message.id })));
                actions.Children.Add(ActionButton("Show", () => Call("reveal", new { path = file.here.path })));
                actions.Children.Add(ActionButton(file.kind == "image" ? "Copy image" : "Copy file",
                    () => CopySelected(new[] { message })));
                var export = Pill("Drag file");
                export.ToolTip = "Drag to Explorer to copy the original";
                Drag(export, () => Run(() => Call("drag_file", new { message = message.id })));
                actions.Children.Add(export);
            }
            else
            {
                var state = file.here.kind;
                bool stop = state == "waiting" || state == "arriving";
                string command = stop ? "stop_file" : state == "removed" ? "put_back" : "get_file";
                actions.Children.Add(ActionButton(stop ? "Stop" : state == "removed" ? "Put back" : "Get",
                    () => Call(command, new { hash = file.hash })));
            }
            panel.Children.Add(actions);
            if (file.image == null) return;
            if (!string.IsNullOrEmpty(file.image.text))
            {
                var snippet = Label(file.image.text.Replace('\n', ' '), 13, true);
                snippet.MaxHeight = 38;
                snippet.TextTrimming = TextTrimming.CharacterEllipsis;
                panel.Children.Add(snippet);
            }
            if (recognizing.Contains(message.id)) panel.Children.Add(Label("Recognizing text…", 13));
            else if (file.here.kind == "yes")
                actions.Children.Add(ActionButton("Recognize text", () => Recognize(message)));
            if (file.image.markdown != null || file.image.text != null)
                actions.Children.Add(ActionButton("Text & Markdown", () => View(message)));
        }

        string FileStatus(Attachment f)
        {
            var size = Size(f.size);
            switch (f.here.kind)
            {
                case "yes": return size;
                case "arriving": return Size(f.here.done) + " of " + size;
                case "waiting":
                    var names = devices.Where(d => f.holders.Contains(d.id)).Select(d => d.name);
                    return size + (f.canGet ? " · Starting soon" : " · Waiting for " +
                        (names.Any() ? string.Join(" or ", names) : "a device with the file"));
                case "removed": return size + " · Recover until " + Local(f.here.deletesAtMs).ToString("g");
                case "cleaned": return size + " · Cleaned up here";
                case "gone": return size + " · Moved or deleted here";
                case "notSaved": return size + " · Not saved here";
                default: throw new InvalidDataException("Unknown attachment status.");
            }
        }

        void Progress(Change change)
        {
            foreach (var m in messages)
            {
                TextBlock label;
                if (m.content.file == null || m.content.file.hash != change.hash || !transfers.TryGetValue(m.id, out label))
                    continue;
                m.content.file.here.done = change.done;
                label.Text = FileStatus(m.content.file);
            }
        }

        void FileMenu(ContextMenu menu, Message m)
        {
            var f = m.content.file;
            if (f.here.kind == "yes")
            {
                menu.Items.Add(Item("Open", () => Call("open_file", new { message = m.id })));
                menu.Items.Add(Item("Save As…", () => Call("save_as", new { message = m.id })));
                menu.Items.Add(Item("Show in Explorer", () => Call("reveal", new { path = f.here.path })));
                if (f.kind == "image")
                    menu.Items.Add(Item("Copy file", () => Call("copy_files", new { messages = new[] { m.id } })));
            }
            if (f.image == null) return;
            menu.Items.Add(Item("Inspect text & Markdown", () => View(m)));
            if (f.image.text != null)
                menu.Items.Add(Item("Copy text", () => Call("copy_text", new { text = f.image.text })));
            if (f.image.markdown != null)
                menu.Items.Add(Item("Copy Markdown", () => Call("copy_text", new { text = f.image.markdown })));
        }

        async Task Recognize(Message message)
        {
            if (!recognizing.Add(message.id)) return;
            Render(false);
            try { await Call("recognize_image", new { message = message.id }); }
            finally { recognizing.Remove(message.id); Render(false); }
        }

        Task<BitmapSource> Preview(string id)
        {
            Task<BitmapSource> result;
            if (!previews.TryGetValue(id, out result)) previews[id] = result = ReadPreview(id);
            return result;
        }

        async Task<BitmapSource> ReadPreview(string id)
        {
            var encoded = await host.Read<string>("preview", new { message = id });
            return await Task.Run(() => Decode(encoded));
        }

        internal static BitmapSource Decode(string encoded)
        {
            using (var input = new MemoryStream(Convert.FromBase64String(encoded)))
            {
                var bitmap = new BitmapImage();
                bitmap.BeginInit();
                bitmap.StreamSource = input;
                bitmap.CacheOption = BitmapCacheOption.OnLoad;
                bitmap.EndInit();
                bitmap.Freeze();
                return bitmap;
            }
        }

        Task View(Message message)
        {
            if (viewer != null) viewer.Close();
            viewer = new MediaWindow(host, Preview, Recognize) { Owner = this };
            viewer.Closed += delegate { viewer = null; };
            viewer.Show();
            viewer.Update(message);
            return Task.CompletedTask;
        }
    }

    internal sealed class MediaWindow : GlassWindow
    {
        readonly IHost host;
        readonly Func<string, Task<BitmapSource>> preview;
        readonly Func<Message, Task> recognize;
        readonly DockPanel layout = new DockPanel();
        readonly StackPanel inspector = new StackPanel { Width = 260 };
        readonly Grid stage = new Grid();
        readonly WrapPanel tools = new WrapPanel();
        MediaElement player;
        string currentPath;
        int revision;
        public string Id { get; private set; }

        public MediaWindow(IHost host, Func<string, Task<BitmapSource>> preview, Func<Message, Task> recognize)
        {
            this.host = host; this.preview = preview; this.recognize = recognize;
            Width = 860; Height = 600; MinWidth = 600; MinHeight = 400;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            Content = layout;
            DockTo(layout, Surface(tools, true), Dock.Bottom);
            DockTo(layout, new ScrollViewer { Content = inspector, VerticalScrollBarVisibility = ScrollBarVisibility.Auto }, Dock.Right);
            layout.Children.Add(stage);
            Closed += delegate { revision++; if (player != null) player.Close(); };
            PreviewKeyDown += (sender, e) =>
            {
                if (e.Key == System.Windows.Input.Key.Escape) Close();
                if (e.Key == System.Windows.Input.Key.C && System.Windows.Input.Keyboard.Modifiers == System.Windows.Input.ModifierKeys.Control &&
                    !(System.Windows.Input.Keyboard.FocusedElement is TextBox))
                {
                    e.Handled = true;
                    Run(() => player == null ? host.Read<object>("copy_image", new { message = Id }) :
                        host.Read<object>("copy_files", new { messages = new[] { Id } }));
                }
            };
        }

        public void Update(Message message)
        {
            Id = message.id;
            var f = message.content.file;
            Title = f.name;
            inspector.Children.Clear();
            inspector.Visibility = f.image == null ? Visibility.Collapsed : Visibility.Visible;
            if (f.image != null)
            {
                if (f.here.kind == "yes")
                    inspector.Children.Add(ActionButton("Recognize text", () => recognize(message)));
                AddText("Text", f.image.text);
                AddText("Markdown", f.image.markdown);
            }
            if (stage.Children.Count > 0 && currentPath == f.here.path) return;
            currentPath = f.here.path;
            int version = ++revision;
            if (player != null) { player.Close(); player = null; }
            tools.Children.Clear();
            stage.Children.Clear();
            if (f.here.kind == "yes")
            {
                tools.Children.Add(ActionButton("Open", () => host.Read<object>("open_file", new { message = Id })));
                tools.Children.Add(ActionButton("Save As…", () => host.Read<object>("save_as", new { message = Id })));
                tools.Children.Add(ActionButton("Copy file", () => host.Read<object>("copy_files", new { messages = new[] { Id } })));
                if (f.kind == "image")
                    tools.Children.Add(ActionButton("Copy image", () => host.Read<object>("copy_image", new { message = Id })));
            }
            if (f.kind == "video" && currentPath != null)
            {
                player = new MediaElement { Source = new Uri(currentPath), LoadedBehavior = MediaState.Manual };
                player.MediaFailed += delegate { Report("Windows could not play this file. Use Open to try your default player."); };
                stage.Children.Add(player);
                tools.Children.Add(ActionButton("Play", () => { player.Play(); return Task.CompletedTask; }));
                tools.Children.Add(ActionButton("Pause", () => { player.Pause(); return Task.CompletedTask; }));
                tools.Children.Add(ActionButton("Restart", () => { player.Position = TimeSpan.Zero; player.Play(); return Task.CompletedTask; }));
                player.Play();
            }
            else
            {
                var image = new Image { Stretch = Stretch.Uniform };
                stage.Children.Add(image);
                if (currentPath == null) tools.Children.Add(Label("Preview only", 13, true));
                Run(async () =>
                {
                    if (currentPath != null)
                    {
                        try
                        {
                            var encoded = await host.Read<string>("picture", new { message = Id });
                            if (version != revision) return;
                            var original = await Task.Run(() => ChatWindow.Decode(encoded));
                            if (version == revision) image.Source = original;
                            return;
                        }
                        catch (InvalidOperationException error)
                        {
                            if (version != revision) return;
                            tools.Children.Add(Label("Preview only. " + error.Message, 13, true));
                        }
                    }
                    var source = await preview(Id);
                    if (version == revision) image.Source = source;
                });
            }
            tools.Children.Add(ActionButton("Done", () => { Close(); return Task.CompletedTask; }));
        }

        void AddText(string title, string value)
        {
            inspector.Children.Add(Label(title, 15));
            if (value == null) { inspector.Children.Add(Label("Not available", 13, true)); return; }
            inspector.Children.Add(ActionButton("Copy " + title, () => host.Read<object>("copy_text", new { text = value })));
            inspector.Children.Add(new TextBox { Text = value, IsReadOnly = true, TextWrapping = TextWrapping.Wrap });
        }
    }
}

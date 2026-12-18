using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace SelfEcho
{
    internal sealed partial class ChatWindow
    {
        readonly List<Message> messages = new List<Message>();
        readonly HashSet<string> chosen = new HashSet<string>();
        readonly HashSet<string> recognizing = new HashSet<string>();
        readonly Dictionary<string, TextBlock> transfers = new Dictionary<string, TextBlock>();
        string anchor;
        string[] dragged;
        int revision;
        long lastChange;
        bool older, loaded;
        MediaWindow viewer;

        void Navigate(string next, string type, bool clearSearch)
        {
            switching = true;
            if (clearSearch) search.Clear();
            peer = next;
            filter = type;
            string draft;
            editor.Text = drafts.TryGetValue(peer ?? "", out draft) ? draft : "";
            switching = false;
            UpdateSend();
            composer.Visibility = search.Text == "" ? Visibility.Visible : Visibility.Collapsed;
            if (clearSearch) editor.Focus();
            anchor = null;
            chosen.Clear();
            messages.Clear();
            previews.Clear();
            loaded = older = false;
            ShowContacts();
            Filters();
            Render(false);
            Run(() => Load(false));
        }

        async Task Load(bool previous)
        {
            int request = ++revision;
            bool finding = search.Text != "";
            if (finding)
            {
                await Task.Delay(180);
                if (request != revision) return;
                var found = await host.Read<Message[]>("search", new { words = search.Text, limit = 200 });
                if (request != revision) return;
                messages.Clear();
                messages.AddRange(found);
                older = false;
            }
            else
            {
                // Rust selects and orders the page. Retry a stale read when an event crossed it.
                object conversation = peer == null ? (object)new { kind = "all" } : new { kind = "with", device = peer };
                var before = previous && messages.Count > 0 ? messages[0].id : null;
                var result = await host.Read<AsOf<Page>>("messages", new { conversation, filter, before, limit = 60 });
                if (request != revision) return;
                if (result.asOf < lastChange) { await Load(previous); return; }
                var batch = result.value.messages;
                if (previous)
                {
                    var known = new HashSet<string>(messages.Select(m => m.id));
                    messages.InsertRange(0, batch.Where(m => !known.Contains(m.id)));
                    older = result.value.hasOlder;
                }
                else
                {
                    int common = batch.Length == 0 ? -1 : messages.FindIndex(m => m.id == batch[0].id);
                    if (common < 0) older = result.value.hasOlder;
                    messages.RemoveRange(Math.Max(0, common), messages.Count - Math.Max(0, common));
                    messages.AddRange(batch);
                }
            }
            bool first = !loaded;
            loaded = true;
            Render(first && !finding, previous);
            if (finding && first) scroll.ScrollToTop();
        }

        void MessagesChanged(Change e, long number)
        {
            lastChange = number;
            if (e.kind == "expired")
            {
                var gone = new HashSet<string>(e.ids);
                messages.RemoveAll(m => gone.Contains(m.id));
                foreach (string id in gone)
                {
                    previews.Remove(id);
                    recognizing.Remove(id);
                    if (viewer != null && viewer.Id == id) viewer.Close();
                }
                Render(false);
            }
            if (e.kind == "changed")
            {
                foreach (var m in e.messages)
                {
                    int index = messages.FindIndex(old => old.id == m.id);
                    if (index >= 0) messages[index] = m;
                    if (viewer != null && viewer.Id == m.id) viewer.Update(m);
                }
                Render(false);
            }
            if (e.kind == "added" || search.Text != "" || !loaded || (messages.Count == 0 && older))
                Run(() => Load(false));
        }

        internal static DateTime Local(long ms)
        {
            return DateTimeOffset.FromUnixTimeMilliseconds(ms).LocalDateTime;
        }

        void Render(bool latestPage, bool prepend = false)
        {
            double remaining = scroll.ScrollableHeight - scroll.VerticalOffset;
            bool bottom = !prepend && search.Text == "" && (latestPage || remaining < 45);
            entries.Children.Clear();
            transfers.Clear();
            chosen.IntersectWith(messages.Select(m => m.id));
            UpdateSelection();
            if (older && messages.Count > 0)
                entries.Children.Add(ActionButton("Load earlier messages", () => Load(true)));
            if (loaded && messages.Count == 0)
            {
                var text = search.Text != "" ? "No matching messages" :
                    filter != "everything" ? "No matching files in this conversation" :
                    devices.Length == 1 ? "Add your other devices to share messages and files." : "No messages yet";
                var empty = Label(text, 16, true);
                empty.Margin = new Thickness(24);
                entries.Children.Add(empty);
                if (devices.Length == 1 && search.Text == "") entries.Children.Add(ActionButton("Add a device", ShowPairing));
            }
            Message previous = null;
            foreach (var message in messages)
            {
                var date = Local(message.atMs);
                bool day = previous == null || date.Date != Local(previous.atMs).Date;
                if (day)
                {
                    var dateLabel = Label(date.Date == DateTime.Today ? "Today" : date.ToString("D"), 12, true);
                    dateLabel.HorizontalAlignment = HorizontalAlignment.Center;
                    dateLabel.Margin = new Thickness(5, 12, 5, 6);
                    entries.Children.Add(dateLabel);
                }
                bool header = day || previous.from != message.from ||
                    (previous.to == null ? null : previous.to.id) != (message.to == null ? null : message.to.id)
                    || Math.Abs(message.atMs - previous.atMs) >= 600000;
                entries.Children.Add(Card(message, header));
                previous = message;
            }
            scroll.UpdateLayout();
            if (bottom) scroll.ScrollToEnd();
            else if (prepend) scroll.ScrollToVerticalOffset(scroll.ScrollableHeight - remaining);
        }

        FrameworkElement Card(Message m, bool header)
        {
            var outer = new StackPanel { Margin = new Thickness(16, header ? 10 : 2, 16, 3),
                HorizontalAlignment = m.isMine ? HorizontalAlignment.Right : HorizontalAlignment.Left, MaxWidth = 470 };
            if (header)
            {
                string direct = m.to == null ? "" : m.isMine ? "  →  " + m.to.name : "  ·  To you only";
                var sender = Label((m.isMine ? "You" : m.fromName) + direct + "   " + Local(m.atMs).ToString("t"), 12, true);
                sender.HorizontalAlignment = outer.HorizontalAlignment;
                outer.Children.Add(sender);
            }
            var inside = new StackPanel();
            if (m.content.kind == "text")
            {
                var text = Selectable(m.content.text);
                inside.Children.Add(text);
            }
            else FileContent(inside, m);
            var controls = new DockPanel();
            var handle = Pill(m.kept ? "Kept  ···" : "···");
            handle.Padding = new Thickness(8, 1, 8, 1);
            handle.ToolTip = "Message actions · Drag to forward";
            handle.VerticalAlignment = VerticalAlignment.Top;
            var menu = new ContextMenu();
            menu.Opened += delegate { Menu(menu, m); };
            handle.Click += delegate { menu.PlacementTarget = handle; menu.IsOpen = true; };
            Drag(handle, () =>
            {
                dragged = Carry(m).Select(item => item.id).ToArray();
                try { DragDrop.DoDragDrop(handle, new DataObject("selfEcho.Messages", "forward"), DragDropEffects.Copy); }
                finally { dragged = null; }
            });
            DockTo(controls, handle, Dock.Right);
            controls.Children.Add(inside);
            var bubble = new Border { Child = controls, CornerRadius = new CornerRadius(16),
                BorderThickness = new Thickness(1), Padding = new Thickness(8, 5, 5, 5),
                ContextMenu = menu, HorizontalAlignment = outer.HorizontalAlignment };
            bubble.SetResourceReference(Border.BackgroundProperty, chosen.Contains(m.id) ? "Selected" :
                m.isMine ? "Outgoing" : "Panel");
            bubble.SetResourceReference(Border.BorderBrushProperty, chosen.Contains(m.id) ? "Ink" : "Line");
            bubble.PreviewMouseLeftButtonDown += (sender, e) =>
            {
                var modifiers = Keyboard.Modifiers;
                if ((modifiers & (ModifierKeys.Control | ModifierKeys.Shift)) == 0) return;
                e.Handled = true;
                int at = messages.IndexOf(m), start = messages.FindIndex(x => x.id == anchor);
                if (modifiers.HasFlag(ModifierKeys.Shift) && start >= 0)
                {
                    if (!modifiers.HasFlag(ModifierKeys.Control)) chosen.Clear();
                    for (int i = Math.Min(start, at); i <= Math.Max(start, at); i++) chosen.Add(messages[i].id);
                }
                else
                {
                    anchor = m.id;
                    if (!chosen.Add(anchor)) chosen.Remove(anchor);
                }
                Render(false);
            };
            outer.Children.Add(bubble);
            if (m.waitingFor.Length > 0)
            {
                string names = string.Join(", ", m.waitingFor.Select(id =>
                {
                    var device = devices.FirstOrDefault(d => d.id == id);
                    return device == null ? "another device" : device.name;
                }));
                outer.Children.Add(Label("Waiting for " + names, 12, true));
            }
            return outer;
        }

        void UpdateSelection()
        {
            selection.Children.Clear();
            if (chosen.Count == 0) return;
            var selected = Selected();
            selection.Children.Add(Label(selected.Length + " selected"));
            if (CanCopy(selected))
                selection.Children.Add(ActionButton(CopyTitle(selected), () => CopySelected(selected)));
            var button = Pill("Send to…");
            button.Click += delegate
            {
                var menu = new ContextMenu { PlacementTarget = button };
                Destinations(menu, selected);
                menu.IsOpen = true;
            };
            selection.Children.Add(button);
            selection.Children.Add(ActionButton("Clear", () => { chosen.Clear(); Render(false); return Task.CompletedTask; }));
        }

        Message[] Selected() { return messages.Where(m => chosen.Contains(m.id)).ToArray(); }
        Message[] Carry(Message m) { return chosen.Contains(m.id) ? Selected() : new[] { m }; }

        static bool CanCopy(Message[] batch)
        {
            return batch.Length > 0 && batch.All(m => m.content.file != null && m.content.file.here.kind == "yes");
        }

        static bool SingleImage(Message[] batch)
        {
            return batch.Length == 1 && batch[0].content.file.kind == "image";
        }

        static string CopyTitle(Message[] batch)
        {
            return batch.Length > 1 ? "Copy files" : SingleImage(batch) ? "Copy image" : "Copy file";
        }

        Task CopySelected(Message[] batch)
        {
            if (!CanCopy(batch)) throw new InvalidOperationException("Choose only attachments saved on this device.");
            return SingleImage(batch) ? Call("copy_image", new { message = batch[0].id }) :
                Call("copy_files", new { messages = batch.Select(m => m.id).ToArray() });
        }

        MenuItem Item(string title, Func<Task> work)
        {
            var item = new MenuItem { Header = new TextBlock { Text = title } };
            item.Click += delegate { Run(work); };
            return item;
        }

        void Menu(ContextMenu menu, Message m)
        {
            menu.Items.Clear();
            var batch = Carry(m);
            var file = m.content.file;
            if (batch.Length == 1)
            {
                if (file == null)
                    menu.Items.Add(Item("Copy text", () => Call("copy_text", new { text = m.content.text })));
                else FileMenu(menu, m);
            }
            if (CanCopy(batch)) menu.Items.Add(Item(CopyTitle(batch), () => CopySelected(batch)));
            var targets = new MenuItem { Header = "Send to" };
            Destinations(targets, batch);
            if (targets.Items.Count > 0) menu.Items.Add(targets);
            menu.Items.Add(Item(m.kept ? "Unkeep" : "Keep", () => Call("set_kept", new { message = m.id, kept = !m.kept })));
            var label = batch.Length == 1 ? "Recall from all devices" : "Recall " + batch.Length + " messages from all devices";
            var recall = Item(label, () => Batch(batch.Select(x => x.id).ToArray(), id => Call("recall", new { message = id })));
            recall.ToolTip = "Permanently remove these messages and unshared, unchanged copies saved by selfEcho. Originals you sent stay in place.";
            menu.Items.Add(recall);
        }

        void Destinations(ItemsControl menu, Message[] batch)
        {
            if (peer != null || search.Text != "") menu.Items.Add(Item("Everyone", () => Forward(batch, null)));
            foreach (var device in devices.Where(d => !d.isThis && (d.id != peer || search.Text != "")))
            {
                var target = device;
                menu.Items.Add(Item(target.Identity, () => Forward(batch, target.id)));
            }
        }

        Task Forward(Message[] batch, string to)
        {
            return Batch(batch.Select(m => m.id).ToArray(), id => Call("forward", new { message = id, to }));
        }

        async Task Batch(string[] ids, Func<string, Task> operation)
        {
            int done = 0;
            try
            {
                foreach (string id in ids) { await operation(id); done++; }
            }
            catch (Exception ex) { throw new InvalidOperationException("Completed " + done + " of " + ids.Length + ". " + ex.Message); }
            chosen.Clear();
            Render(false);
        }

        static void Drag(FrameworkElement source, Action start)
        {
            Point? down = null;
            source.PreviewMouseLeftButtonDown += (sender, e) => down = e.GetPosition(source);
            source.PreviewMouseMove += (sender, e) =>
            {
                if (!down.HasValue || e.LeftButton != MouseButtonState.Pressed) return;
                var delta = e.GetPosition(source) - down.Value;
                if (Math.Abs(delta.X) < SystemParameters.MinimumHorizontalDragDistance &&
                    Math.Abs(delta.Y) < SystemParameters.MinimumVerticalDragDistance) return;
                down = null;
                source.ReleaseMouseCapture();
                start();
            };
        }

        void DropTarget(FrameworkElement element, Func<string> target, bool forward)
        {
            element.AllowDrop = true;
            element.PreviewDragOver += (sender, e) =>
            {
                bool valid = e.Data.GetDataPresent(DataFormats.FileDrop) ||
                    (forward && target() != peer && dragged != null);
                e.Effects = valid ? DragDropEffects.Copy : DragDropEffects.None;
                e.Handled = true;
                if (valid) element.Effect = new System.Windows.Media.Effects.DropShadowEffect {
                    BlurRadius = 9, ShadowDepth = 0, Color = Colors.DodgerBlue };
            };
            element.PreviewDragLeave += delegate { element.Effect = null; };
            element.PreviewDrop += (sender, e) =>
            {
                element.Effect = null;
                e.Handled = true;
                string to = target();
                var paths = e.Data.GetData(DataFormats.FileDrop) as string[];
                if (paths != null) Run(() => Call("send_files", new { paths, to }));
                else if (forward && to != peer)
                {
                    var ids = dragged;
                    if (ids != null) Run(() => Batch(ids, id => Call("forward", new { message = id, to })));
                }
            };
        }
    }
}

using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows.Threading;

namespace SelfEcho
{
    internal interface IHost
    {
        Task<T> Read<T>(string command, object args = null);
        void Notify(string command, object args);
    }

    // Only the dispatcher touches pending calls. Events may arrive before the first reply.
    internal sealed class Host : IHost
    {
        readonly StreamWriter output;
        readonly StreamReader input;
        volatile bool disconnected;

        public Host(Stream requests, Stream replies)
        {
            output = new StreamWriter(requests, new UTF8Encoding(false)) { AutoFlush = true };
            input = new StreamReader(replies, Encoding.UTF8);
        }

        readonly Dictionary<int, TaskCompletionSource<object>> pending = new Dictionary<int, TaskCompletionSource<object>>();
        readonly JavaScriptSerializer json = Serializer();
        int sequence;

        static JavaScriptSerializer Serializer()
        {
            return new JavaScriptSerializer { MaxJsonLength = 64 * 1024 * 1024, RecursionLimit = 32 };
        }

        public async Task<T> Read<T>(string command, object args = null)
        {
            int id = ++sequence;
            var reply = new TaskCompletionSource<object>();
            pending.Add(id, reply);
            try
            {
                Write(id, command, args);
                object result = await reply.Task;
                if (result == null && typeof(T).IsValueType)
                    throw new InvalidDataException("The host did not return a value for " + command + ".");
                return json.ConvertToType<T>(result);
            }
            finally { pending.Remove(id); }
        }

        public void Notify(string command, object args)
        {
            if (disconnected) return;
            try { Write(0, command, args); }
            catch (IOException)
            {
                // Shutdown closes the pipes before WPF raises Closing and Deactivated.
                disconnected = true;
                System.Windows.Application.Current.Shutdown(1);
            }
        }

        void Write(int id, string command, object args)
        {
            var line = json.Serialize(new { id, command, args });
            if (Encoding.UTF8.GetByteCount(line) + 2 > 16 * 1024 * 1024)
                throw new InvalidOperationException("The request is too large. Send a smaller selection.");
            output.WriteLine(line);
        }

        public void Listen(Dispatcher ui, Action<Packet> receive, Action<bool> ended)
        {
            Task.Run(() =>
            {
                var parser = Serializer();
                try
                {
                    string line;
                    while ((line = input.ReadLine()) != null)
                    {
                        var packet = parser.Deserialize<Packet>(line);
                        ui.Invoke(() =>
                        {
                            if (packet.id == 0) { receive(packet); return; }
                            TaskCompletionSource<object> reply;
                            if (!pending.TryGetValue(packet.id, out reply)) return;
                            if (packet.error != null) reply.SetException(new InvalidOperationException(packet.error));
                            else reply.SetResult(packet.result);
                        });
                    }
                    disconnected = true;
                    ui.BeginInvoke(ended, false);
                }
                catch (Exception)
                {
                    // Never print malformed frames, which can include a pairing code.
                    disconnected = true;
                    if (!ui.HasShutdownStarted) ui.BeginInvoke(ended, true);
                }
            });
        }
    }

    internal sealed class Packet
    {
        public int id { get; set; }
        public string kind { get; set; }
        public string error { get; set; }
        public object result { get; set; }
        public bool enabled { get; set; }
        public Change phase { get; set; }
        public Change @event { get; set; }
        public Bounds bounds { get; set; }
    }

    internal sealed class Bounds
    {
        public double left { get; set; }
        public double top { get; set; }
        public double width { get; set; }
        public double height { get; set; }
    }

    internal sealed class Change
    {
        public string kind { get; set; }
        public string text { get; set; }
        public bool paused { get; set; }
        public long number { get; set; }
        public Change @event { get; set; }
        public string id { get; set; }
        public string[] ids { get; set; }
        public Message[] messages { get; set; }
        public bool running { get; set; }
        public string error { get; set; }
        public string hash { get; set; }
        public long done { get; set; }
        public long size { get; set; }
        public Activity activity { get; set; }
        public string reason { get; set; }
        public Peer device { get; set; }
    }
    internal sealed class AsOf<T>
    {
        public long asOf { get; set; }
        public T value { get; set; }
    }
    internal sealed class Page
    {
        public Message[] messages { get; set; }
        public bool hasOlder { get; set; }
    }
    internal sealed class Peer
    {
        public string id { get; set; }
        public string name { get; set; }
        public string platform { get; set; }
        public bool online { get; set; }
        public bool isThis { get; set; }
        public string ip { get; set; }
        public long behind { get; set; }
        public long? lastSeenMs { get; set; }
        public bool isInviting { get; set; }
        public string Identity { get { return name + " · " + id.Substring(0, Math.Min(id.Length, 8)); } }
    }
    internal sealed class Message
    {
        public string id { get; set; }
        public string from { get; set; }
        public string fromName { get; set; }
        public Peer to { get; set; }
        public bool isMine { get; set; }
        public long atMs { get; set; }
        public Body content { get; set; }
        public bool kept { get; set; }
        public string[] waitingFor { get; set; }
    }
    internal sealed class Body
    {
        public string kind { get; set; }
        public string text { get; set; }
        public Attachment file { get; set; }
    }
    internal sealed class Attachment
    {
        public string hash { get; set; }
        public string name { get; set; }
        public long size { get; set; }
        public string kind { get; set; }
        public Picture image { get; set; }
        public Picture video { get; set; }
        public Location here { get; set; }
        public string[] holders { get; set; }
        public bool canGet { get; set; }
        public long deletesAtMs { get; set; }
    }
    internal sealed class Picture
    {
        public string text { get; set; }
        public string markdown { get; set; }
        public long durationMs { get; set; }
    }
    internal sealed class Location
    {
        public string kind { get; set; }
        public string path { get; set; }
        public long done { get; set; }
        public long deletesAtMs { get; set; }
    }
    internal sealed class Activity
    {
        public Flow receiving { get; set; }
        public Flow sending { get; set; }
        public long undelivered { get; set; }
    }
    internal sealed class Flow
    {
        public long files { get; set; }
        public long doneBytes { get; set; }
        public long totalBytes { get; set; }
    }
    internal sealed class Firewall
    {
        public string kind { get; set; }
        public string fix { get; set; }
        public string text { get; set; }
    }
}

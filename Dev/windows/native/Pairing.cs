using System;
using System.Globalization;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Xml.Linq;

namespace SelfEcho
{
    internal sealed class Invitation
    {
        public string code { get; set; }
        public string address { get; set; }
        public long endsAtMs { get; set; }
    }
    internal sealed class InviteView
    {
        public Invitation invitation { get; set; }
        public string qrSvg { get; set; }
    }

    internal sealed class PairWindow : GlassWindow
    {
        readonly IHost host;
        readonly StackPanel details = new StackPanel();
        readonly StackPanel nearby = new StackPanel();
        readonly TextBox address = new TextBox();
        readonly TextBox code = new TextBox();
        int revision;
        bool inviting, joining;

        public PairWindow(IHost host)
        {
            this.host = host;
            Title = "Add a device";
            Width = 470; Height = 590; MinWidth = 380; MinHeight = 390;
            WindowStartupLocation = WindowStartupLocation.CenterOwner;
            details.Margin = new Thickness(16);
            var panel = new DockPanel();
            DockTo(panel, Surface(Row(ActionButton("Show a code", Invite), ActionButton("Enter a code", JoinForm))), Dock.Top);
            panel.Children.Add(new ScrollViewer { Content = details, VerticalScrollBarVisibility = ScrollBarVisibility.Auto });
            Content = panel;
            Loaded += delegate { Run(Invite); };
            Closed += delegate { revision++; if (inviting) Run(Stop); };
        }

        async Task Stop()
        {
            inviting = false;
            await host.Read<object>("stop_inviting");
        }

        async Task Invite()
        {
            int request = ++revision;
            joining = false;
            details.Children.Clear();
            if (inviting) await Stop();
            if (request != revision) return;
            inviting = true;
            var shown = await host.Read<InviteView>("invite");
            if (request != revision) return;
            var invite = shown.invitation;
            details.Children.Add(Label("Enter this code on your other device.", 16));
            var digits = Label(invite.code, 30);
            digits.HorizontalAlignment = HorizontalAlignment.Center;
            details.Children.Add(digits);
            // The host generates a single path of QR runs. Never load XML as executable XAML.
            var svg = XElement.Parse(shown.qrSvg);
            double side = double.Parse(svg.Attribute("viewBox").Value.Split(' ')[2], CultureInfo.InvariantCulture);
            var grid = new Canvas { Background = Brushes.White, Width = side, Height = side };
            grid.Children.Add(new System.Windows.Shapes.Path {
                Data = Geometry.Parse(svg.Elements().Single().Attribute("d").Value), Fill = Brushes.Black });
            var qr = new Viewbox { Child = grid, Height = 218, Margin = new Thickness(10) };
            RenderOptions.SetEdgeMode(qr, EdgeMode.Aliased);
            details.Children.Add(qr);
            if (invite.address != null) details.Children.Add(new TextBox { Text = invite.address, IsReadOnly = true });
            details.Children.Add(Label("Expires at " + ChatWindow.Local(invite.endsAtMs).ToString("T"), 13, true));
            details.Children.Add(ActionButton("Stop sharing", async () => { revision++; await Stop(); details.Children.Clear(); }));
        }

        async Task JoinForm()
        {
            int request = ++revision;
            if (inviting) await Stop();
            if (request != revision) return;
            joining = true;
            details.Children.Clear();
            details.Children.Add(Label("Code on the other device"));
            details.Children.Add(code);
            details.Children.Add(Label("Nearby devices"));
            details.Children.Add(nearby);
            details.Children.Add(Label("Or enter its address, including the port"));
            details.Children.Add(address);
            details.Children.Add(ActionButton("Join by address", () => Join(null), "Accent"));
            await Nearby();
        }

        internal static string Digits(string input)
        {
            var result = new string(input.Where(c => !char.IsWhiteSpace(c))
                .Select(c => c >= '０' && c <= '９' ? (char)(c - '０' + '0') : c).ToArray());
            if (result.Length != 6 || result.Any(c => c < '0' || c > '9'))
                throw new InvalidOperationException("Enter the six digits shown on the other device.");
            return result;
        }

        async Task Join(Peer peer)
        {
            var digits = Digits(code.Text);
            IsEnabled = false;
            try
            {
                if (peer == null) await host.Read<Peer>("join_address", new { address = address.Text.Trim(), code = digits });
                else await host.Read<Peer>("join", new { device = peer.id, code = digits });
                code.Clear();
                if (IsVisible) Close();
            }
            finally { IsEnabled = true; }
        }

        async Task Nearby()
        {
            int request = ++revision;
            var peers = await host.Read<Peer[]>("nearby");
            if (request != revision) return;
            nearby.Children.Clear();
            foreach (var peer in peers.OrderByDescending(p => p.isInviting))
                nearby.Children.Add(ActionButton(peer.Identity + (peer.isInviting ? " · Showing a code" : ""), () => Join(peer)));
            if (peers.Length == 0) nearby.Children.Add(Label("No devices found yet", 13, true));
        }

        public void Change(Change e)
        {
            if (joining && e.kind == "nearby") Run(Nearby);
            if (!inviting || (e.kind != "invitationEnded" && e.kind != "joined")) return;
            revision++;
            inviting = false;
            details.Children.Clear();
            details.Children.Add(Label(e.kind == "joined" ? e.device.name + " joined." : e.reason));
        }
    }
}

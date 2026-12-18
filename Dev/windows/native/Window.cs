using Microsoft.Win32;
using System;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Markup;
using System.Windows.Media;

namespace SelfEcho
{
    internal static class Program
    {
        [STAThread]
        public static int Main()
        {
            var app = new Application();
            using (var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream("Glass.xaml"))
                app.Resources = (ResourceDictionary)XamlReader.Load(stream);
            var host = new Host(Console.OpenStandardOutput(), Console.OpenStandardInput());
            var window = new ChatWindow(host);
            host.Listen(app.Dispatcher, window.Receive, failed => app.Shutdown(failed ? 1 : 0));
            return app.Run();
        }
    }

    internal class GlassWindow : Window
    {
        const int ImmersiveDark = 20, SystemBackdrop = 38, Acrylic = 3, None = 1;
        [DllImport("dwmapi.dll")]
        static extern int DwmSetWindowAttribute(IntPtr hwnd, int attribute, ref int value, int size);
        [DllImport("dwmapi.dll")]
        static extern int DwmExtendFrameIntoClientArea(IntPtr hwnd, ref Margins margins);
        [StructLayout(LayoutKind.Sequential)]
        struct Margins { public int left, right, top, bottom; }

        protected GlassWindow()
        {
            FontFamily = new FontFamily("Segoe UI Variable Text, Segoe UI");
            FontSize = 14;
            UseLayoutRounding = true;
            SetResourceReference(ForegroundProperty, "Ink");
            Background = ColorBrush("#1A1A1E");
            SourceInitialized += delegate
            {
                Material();
                SystemEvents.UserPreferenceChanged += AppearanceChanged;
            };
            Closed += delegate { SystemEvents.UserPreferenceChanged -= AppearanceChanged; };
        }

        void AppearanceChanged(object sender, UserPreferenceChangedEventArgs e)
        {
            Dispatcher.BeginInvoke(new Action(() => { if (IsVisible) Material(); }));
        }

        void Material()
        {
            var hwnd = new WindowInteropHelper(this).Handle;
            var target = HwndSource.FromHwnd(hwnd).CompositionTarget;
            bool contrast = SystemParameters.HighContrast;
            bool transparent = !contrast && !Equals(Registry.GetValue(
                @"HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "EnableTransparency", null), 0);
            int dark = 1, effect = transparent ? Acrylic : None;
            var margins = new Margins { left = -1, top = -1, right = -1, bottom = -1 };
            bool glass = DwmSetWindowAttribute(hwnd, ImmersiveDark, ref dark, 4) >= 0 &&
                         DwmSetWindowAttribute(hwnd, SystemBackdrop, ref effect, 4) >= 0 &&
                         transparent && DwmExtendFrameIntoClientArea(hwnd, ref margins) >= 0;
            target.BackgroundColor = glass ? Colors.Transparent : Color.FromRgb(26, 26, 30);
            Background = glass ? ColorBrush("#9208080B") : ColorBrush("#1A1A1E");
            if (contrast)
            {
                Background = SystemColors.WindowBrush;
                Resources["Ink"] = SystemColors.WindowTextBrush;
                Resources["Detail"] = SystemColors.WindowTextBrush;
                Resources["Line"] = SystemColors.WindowTextBrush;
                foreach (var name in new[] { "Pill", "Panel", "Outgoing", "Hover", "Accent", "Selected" })
                    Resources[name] = SystemColors.WindowBrush;
            }
            else Resources.Clear();
        }

        protected static SolidColorBrush ColorBrush(string value)
        {
            var brush = new SolidColorBrush((Color)ColorConverter.ConvertFromString(value));
            brush.Freeze();
            return brush;
        }

        protected static TextBlock Label(string text, double size = 14, bool detail = false)
        {
            var label = new TextBlock { Text = text, FontSize = size, TextWrapping = TextWrapping.Wrap,
                VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(5, 2, 5, 2) };
            label.SetResourceReference(TextBlock.ForegroundProperty, detail ? "Detail" : "Ink");
            return label;
        }

        protected static Border Surface(UIElement child, bool top = false)
        {
            var border = new Border { Child = child, Padding = new Thickness(10, 8, 10, 8),
                BorderThickness = top ? new Thickness(0, 1, 0, 0) : new Thickness(0, 0, 0, 1) };
            border.SetResourceReference(Border.BackgroundProperty, "Panel");
            border.SetResourceReference(Border.BorderBrushProperty, "Line");
            return border;
        }

        protected static void DockTo(DockPanel panel, UIElement child, Dock dock)
        {
            DockPanel.SetDock(child, dock);
            panel.Children.Add(child);
        }

        protected static StackPanel Row(params UIElement[] children)
        {
            var panel = new StackPanel { Orientation = Orientation.Horizontal };
            foreach (var child in children) panel.Children.Add(child);
            return panel;
        }

        protected async void Run(Func<Task> work)
        {
            try { await work(); }
            catch (Exception ex) { Report(ex.Message); }
        }

        protected virtual void Report(string message)
        {
            if (IsVisible) MessageBox.Show(this, message, "selfEcho", MessageBoxButton.OK, MessageBoxImage.Warning);
        }

        protected static Button Pill(string title, string color = "Pill")
        {
            var button = new Button { Content = title };
            button.SetResourceReference(BackgroundProperty, color);
            return button;
        }

        protected Button ActionButton(string title, Func<Task> work, string color = "Pill")
        {
            var button = Pill(title, color);
            button.Click += delegate { Run(async () =>
            {
                button.IsEnabled = false;
                try { await work(); }
                finally { button.IsEnabled = true; }
            }); };
            return button;
        }
    }
}

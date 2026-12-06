// FRIDAY: the assistant's place in the menu bar (a skeleton for now). It will be a small local model that can talk
// (voice: "Friday"), search the web, write emails and messages, and keep a memory of what you like. Until a model is
// picked, its panel says so. Switched off in Settings > Menu Bar.
using System.Windows;
using System.Windows.Controls;

namespace Glass
{
    public static class Friday
    {
        public const string Name = "FRIDAY";

        public static void Fill(Dropdown d)
        {
            d.Add(Dropdown.Header(Name, null));
            d.Add(Dropdown.Info("Your assistant isn't set up yet."));
            d.Add(Dropdown.Info("Coming: a small model on this laptop that you can talk to, that searches the web, writes emails and messages, and remembers what you like."));
            var ask = new TextBox { FontFamily = Theme.Text, FontSize = 13, Foreground = Theme.Secondary, Background = Theme.Fill, BorderBrush = Theme.Faint,
                                    Padding = new Thickness(8, 5, 8, 6), Margin = new Thickness(10, 8, 10, 6), IsEnabled = false, Text = "Ask " + Name + "…" };
            d.Add(ask);
        }
    }
}

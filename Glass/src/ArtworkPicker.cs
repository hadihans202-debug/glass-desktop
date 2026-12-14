using System;
using System.IO;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Glass
{
    sealed class ArtworkPicker : GlassWindow
    {
        byte[] selected;
        volatile bool closed;
        bool saving;

        internal ArtworkPicker(Game game, bool hero, Action changed)
        {
            Radius = 18;
            GlassWidth = Math.Min(510, SystemParameters.WorkArea.Width - 40);
            SizeToContent = SizeToContent.Height;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            Topmost = true;
            var content = new StackPanel { Margin = new Thickness(16) };
            content.Children.Add(Dropdown.Text(hero ? "Choose Hero Banner" : "Choose Library Cover", 18, Theme.Primary, true));
            var heading = Dropdown.Text(game.Name, 12, Theme.Secondary, false);
            heading.Margin = new Thickness(0, 4, 0, 10);
            content.Children.Add(heading);
            var choices = new WrapPanel();
            content.Children.Add(new ScrollViewer { Content = choices, MaxHeight = Math.Min(310, SystemParameters.WorkArea.Height * 0.43) });
            var status = Dropdown.Text(GameLib.HasCoverKey ? "Looking for artwork…" : "Add a SteamGridDB key in Games Options, or choose a file.", 12, Theme.Secondary, false);
            status.TextWrapping = TextWrapping.Wrap;
            status.Margin = new Thickness(0, 8, 0, 10);
            content.Children.Add(status);
            var buttons = new WrapPanel();
            content.Children.Add(buttons);
            Root.Children.Add(content);
            Title = hero ? "Choose Hero Banner" : "Choose Library Cover";
            Closed += (s, e) => closed = true;

            Button apply = MakeButton("Use Artwork");
            apply.IsEnabled = false;
            Button file = MakeButton("From File…"), reset = MakeButton("Reset"), cancel = MakeButton("Cancel");
            foreach (Button button in new[] { file, reset, apply, cancel }) buttons.Children.Add(button);
            Action<Func<byte[]>> save = get =>
            {
                if (saving) return;
                saving = true;
                buttons.IsEnabled = false;
                status.Text = "Saving artwork…";
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    bool ok;
                    try { GameLib.SaveArtwork(game, hero, get()); ok = true; }
                    catch (Exception) { ok = false; }
                    Dispatcher.BeginInvoke(new Action(() =>
                    {
                        if (ok) changed();
                        if (closed) return;
                        if (ok) { Close(); return; }
                        saving = false;
                        buttons.IsEnabled = true;
                        status.Text = "Couldn’t use that artwork. Choose a valid image under 6 MB.";
                    }));
                });
            };
            apply.Click += (s, e) => { byte[] pick = selected; if (pick != null) save(() => pick); };
            reset.Click += (s, e) => save(() => null);
            cancel.Click += (s, e) => Close();
            file.Click += (s, e) =>
            {
                var dialog = new Microsoft.Win32.OpenFileDialog { Filter = "Images|*.png;*.jpg;*.jpeg;*.bmp;*.webp", CheckFileExists = true };
                if (dialog.ShowDialog(this) == true)
                {
                    string path = dialog.FileName;
                    status.Text = "Reading local artwork…";
                    ThreadPool.QueueUserWorkItem(_ =>
                    {
                        try
                        {
                            byte[] bytes = GameLib.ArtworkFile(path);
                            ImageSource preview = Preview(bytes, hero);
                            Dispatcher.BeginInvoke(new Action(() =>
                            {
                                if (closed || saving) return;
                                Pick(choices, preview, bytes, hero, apply, status);
                                ((Button)choices.Children[choices.Children.Count - 1]).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                                status.Text = "Local image selected";
                            }));
                        }
                        catch (Exception)
                        {
                            Dispatcher.BeginInvoke(new Action(() =>
                            { if (!closed && !saving) status.Text = "Couldn’t read the image. Choose an image under 6 MB."; }));
                        }
                    });
                }
            };
            PreviewKeyDown += (s, e) =>
            {
                if (e.Key == System.Windows.Input.Key.Escape && !saving) { Close(); e.Handled = true; }
            };
            Loaded += (s, e) =>
            {
                if (!GameLib.HasCoverKey) return;
                ThreadPool.QueueUserWorkItem(_ =>
                {
                    int found = 0;
                    try
                    {
                        foreach (byte[] bytes in GameLib.ArtworkOptions(game, hero))
                        {
                            if (closed) break;
                            byte[] current = bytes;
                            ImageSource preview = Preview(bytes, hero);
                            found++;
                            Dispatcher.BeginInvoke(new Action(() => { if (!closed) Pick(choices, preview, current, hero, apply, status); }));
                        }
                        if (found == 0) Dispatcher.BeginInvoke(new Action(() =>
                        { if (!closed && !saving && selected == null) status.Text = "No artwork found. You can choose a file."; }));
                    }
                    catch (Exception)
                    {
                        Dispatcher.BeginInvoke(new Action(() =>
                        { if (!closed && !saving && selected == null) status.Text = "Couldn’t load artwork. You can choose a file."; }));
                    }
                });
            };
        }

        static Button MakeButton(string label)
        {
            return new Button { Content = label, Padding = new Thickness(10, 5, 10, 5), Margin = new Thickness(0, 0, 6, 6),
                MinHeight = 28, Background = Theme.Fill, Foreground = Theme.Primary, BorderBrush = Theme.FillHover };
        }

        void Pick(WrapPanel choices, ImageSource preview, byte[] bytes, bool hero, Button apply, TextBlock status)
        {
            var tile = MakeButton("");
            string label = "Artwork " + (choices.Children.Count + 1);
            System.Windows.Automation.AutomationProperties.SetName(tile, label);
            tile.Content = new Image { Source = preview, Width = hero ? 133 : 81, Height = hero ? 48 : 122, Stretch = Stretch.Uniform };
            tile.Click += (s, e) =>
            {
                if (saving) return;
                selected = bytes;
                apply.IsEnabled = true;
                status.Text = label + " selected";
                foreach (Button b in choices.Children) b.BorderBrush = b == tile ? Theme.Accent : Theme.FillHover;
            };
            choices.Children.Add(tile);
            if (!saving && selected == null) status.Text = "Choose artwork, or use an image from your PC.";
        }

        static ImageSource Preview(byte[] bytes, bool hero)
        {
            using (var stream = new MemoryStream(bytes))
            {
                var image = new BitmapImage();
                image.BeginInit();
                image.StreamSource = stream;
                image.DecodePixelWidth = hero ? 320 : 160;
                image.CacheOption = BitmapCacheOption.OnLoad;
                image.EndInit();
                image.Freeze();
                return image;
            }
        }
    }
}

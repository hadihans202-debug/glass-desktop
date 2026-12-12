// Dragging files out of Glass (Now Bar shelf, Downloads stack) into Explorer or any app. Glass runs as admin, and
// Windows refuses drag-and-drop between an admin window and normal ones. So the drag itself is done by a second,
// tiny copy of Glass.exe started as you (not admin) with "--drag <list file>": it puts a 1-pixel window under the
// mouse and runs the drag from there, then writes how it ended ("<list>.done") so Glass can take the file off the shelf.
using System;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows.Threading;

namespace Glass
{
    public static class DragOut
    {
        [DllImport("user32.dll")] static extern bool ReleaseCapture();

        // In Glass (admin): hand the drag to a helper running as you; done(true) once the files were dropped somewhere
        public static void Start(string[] files, Action<bool> done)
        {
            try
            {
                // Leftovers of earlier drags (a helper that finished after Glass stopped waiting)
                foreach (string old in Directory.GetFiles(Path.GetTempPath(), "glass-drag-*")) if (File.GetLastWriteTimeUtc(old) < DateTime.UtcNow.AddMinutes(-10)) try { File.Delete(old); } catch { }
                string list = Path.Combine(Path.GetTempPath(), "glass-drag-" + DateTime.UtcNow.Ticks + ".txt");
                File.WriteAllLines(list, files);
                ReleaseCapture(); // the button-down went to Glass; the helper's drag takes the mouse from here
                Native.RunAsUser(System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName, "--drag \"" + list + "\"");
                DateTime until = DateTime.UtcNow.AddMinutes(2);
                var t = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(400) };
                t.Tick += (s, e) =>
                {
                    string result = list + ".done";
                    if (!File.Exists(result) && DateTime.UtcNow < until) return;
                    t.Stop();
                    bool dropped = File.Exists(result) && File.ReadAllText(result).Trim() != "None";
                    foreach (string f in new[] { list, result, list + ".error" }) try { File.Delete(f); } catch { } // (the helper may still write .done after a timeout: cleaned up next run)
                    if (done != null) done(dropped);
                };
                t.Start();
            }
            catch (Exception e) { Log.Write("drag out: " + e.GetType().Name); } // (messages hold temp paths: the user name)
        }

        // Files dropped on the dock's Trash go to the Recycle Bin as you, not as admin: Windows then refuses system
        // files like it does in Explorer (and a fake drop message from another program can't make admin Glass delete anything)
        public static void Trash(System.Collections.Generic.List<string> files)
        {
            try
            {
                long since = DateTime.UtcNow.ToFileTimeUtc(); // (Undo brings back only what this sends)
                string list = Path.Combine(Path.GetTempPath(), "glass-trash-" + DateTime.UtcNow.Ticks + ".txt");
                File.WriteAllLines(list, files);
                if (Native.RunAsUser(System.Diagnostics.Process.GetCurrentProcess().MainModule.FileName, "--trash \"" + list + "\""))
                {
                    var put = new System.Collections.Generic.List<string>(files); // (the helper deletes its list)
                    Confirmations.Show("trash", "\uE74D", files.Count, n => "Moved " + Confirmations.Items(n) + " to the Trash", () => Confirmations.Restore(put, since));
                }
            }
            catch (Exception e) { Log.Write("trash: " + e.GetType().Name); }
        }

        // In the helper (normal user): each file or folder to the Recycle Bin (undoable); Windows asks/complains as usual
        public static void Recycle(string list)
        {
            try
            {
                foreach (string f in File.ReadAllLines(list).Where(x => x.Length > 0))
                    try
                    {
                        if (Directory.Exists(f)) Microsoft.VisualBasic.FileIO.FileSystem.DeleteDirectory(f, Microsoft.VisualBasic.FileIO.UIOption.OnlyErrorDialogs, Microsoft.VisualBasic.FileIO.RecycleOption.SendToRecycleBin);
                        else if (File.Exists(f)) Microsoft.VisualBasic.FileIO.FileSystem.DeleteFile(f, Microsoft.VisualBasic.FileIO.UIOption.OnlyErrorDialogs, Microsoft.VisualBasic.FileIO.RecycleOption.SendToRecycleBin);
                    }
                    catch { } // (in use, no rights, or you pressed Cancel: left where it is)
            }
            finally { try { File.Delete(list); } catch { } }
        }

        // In the helper (normal user, no WPF): a 1-pixel window under the mouse runs the drag while the button is down
        public static void Run(string list)
        {
            string result = "None";
            try
            {
                string[] files = File.ReadAllLines(list).Where(x => x.Length > 0).ToArray();
                var where = System.Windows.Forms.Cursor.Position;
                var f = new System.Windows.Forms.Form
                {
                    FormBorderStyle = System.Windows.Forms.FormBorderStyle.None, ShowInTaskbar = false, TopMost = true, Opacity = 0.01,
                    StartPosition = System.Windows.Forms.FormStartPosition.Manual, Left = where.X - 1, Top = where.Y - 1, Width = 3, Height = 3
                };
                f.Shown += (s, e) =>
                {
                    f.Activate();
                    if ((System.Windows.Forms.Control.MouseButtons & System.Windows.Forms.MouseButtons.Left) != 0) // still held: drag
                        result = f.DoDragDrop(new System.Windows.Forms.DataObject(System.Windows.Forms.DataFormats.FileDrop, files),
                            System.Windows.Forms.DragDropEffects.Copy | System.Windows.Forms.DragDropEffects.Move | System.Windows.Forms.DragDropEffects.Link).ToString();
                    f.Close();
                };
                System.Windows.Forms.Application.Run(f);
            }
            catch (Exception e) { result = "None"; try { File.AppendAllText(list + ".error", e.ToString()); } catch { } }
            try { File.WriteAllText(list + ".done", result); } catch { }
        }
    }
}

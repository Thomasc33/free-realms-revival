using System; using System.Diagnostics; using System.Drawing; using System.IO; using System.Windows.Forms;
static class Hub {
  static string Root = AppDomain.CurrentDomain.BaseDirectory;
  static Color Bg = Color.FromArgb(24,28,36), Card = Color.FromArgb(38,44,56), Accent = Color.FromArgb(232,160,72);
  static void Open(string rel) {
    string p = Path.Combine(Root, rel);
    if (!File.Exists(p)) { MessageBox.Show("Not found:\n" + p, "Realms Hub"); return; }
    try { Process.Start(new ProcessStartInfo(p) { WorkingDirectory = Path.GetDirectoryName(p), UseShellExecute = true }); }
    catch (Exception e) { MessageBox.Show(e.Message, "Realms Hub"); }
  }
  static void Row(Form f, int y, string name, string desc, string rel) {
    var p = new Panel { Left = 24, Top = y, Width = 592, Height = 88, BackColor = Card };
    p.Controls.Add(new Label { Text = name, Left = 18, Top = 14, Width = 420, Height = 26, ForeColor = Color.White, Font = new Font("Segoe UI Semibold", 12f) });
    p.Controls.Add(new Label { Text = desc, Left = 18, Top = 44, Width = 420, Height = 34, ForeColor = Color.FromArgb(180,188,200), Font = new Font("Segoe UI", 9f) });
    var b = new Button { Text = "Open", Left = 462, Top = 24, Width = 110, Height = 40, FlatStyle = FlatStyle.Flat, BackColor = Accent, ForeColor = Bg, Font = new Font("Segoe UI Semibold", 10f) };
    b.FlatAppearance.BorderSize = 0; b.Click += delegate { Open(rel); };
    p.Controls.Add(b); f.Controls.Add(p);
  }
  [STAThread] static void Main(string[] args) {
    Application.EnableVisualStyles();
    var f = new Form { Text = "Realms Hub", ClientSize = new Size(640, 400), BackColor = Bg, FormBorderStyle = FormBorderStyle.FixedSingle, MaximizeBox = false, StartPosition = FormStartPosition.CenterScreen };
    f.Controls.Add(new Label { Text = "Realms Hub", Left = 22, Top = 16, Width = 580, Height = 36, ForeColor = Color.White, Font = new Font("Segoe UI Semibold", 17f) });
    f.Controls.Add(new Label { Text = "Unofficial menu for community fan projects", Left = 24, Top = 54, Width = 580, Height = 20, ForeColor = Color.FromArgb(180,188,200), Font = new Font("Segoe UI", 9f) });
    Row(f, 88, "Expanded (start here)", "Most quests. Can run privately on this PC. Rust server.", @"expanded\osfr-launcher.exe");
    Row(f, 188, "Evergrove", "Focused on building houses. Online fan server.", @"evergrove\Free Realms Evergrove.exe");
    Row(f, 288, "OSFR / Sanctuary", "The original open source team's launcher.", @"osfr\OSFR Launcher.exe");
    if (args.Length == 2 && args[0] == "--shot") {
      f.Show(); Application.DoEvents();
      using (var bmp = new Bitmap(f.Width, f.Height)) { f.DrawToBitmap(bmp, new Rectangle(0,0,f.Width,f.Height)); bmp.Save(args[1]); }
      return;
    }
    Application.Run(f);
  }
}

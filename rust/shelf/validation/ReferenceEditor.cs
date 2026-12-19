// Build with .NET Framework so the installed Pegline WPF controls are measured
// by their own renderer. Neither Main nor the clipboard watcher is started.
using System;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Runtime.Serialization;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;

static class ReferenceEditor {
    static readonly BindingFlags Instance = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance;
    static string output;
    static StreamWriter metrics;
    static Assembly pegline;

    static object Construct(string name, params object[] args) {
        return Activator.CreateInstance(pegline.GetType("Pegline."+name,true),Instance,null,args,null);
    }

    static void Inspect(string name, Visual visual, Visual root) {
        var control = visual as Button;
        if(control!=null) {
            var box=control.TransformToAncestor(root).TransformBounds(new Rect(control.RenderSize));
            metrics.WriteLine("{0},{1},{2:F2},{3:F2},{4:F2},{5:F2}",name,control.Content,box.X,box.Y,box.Width,box.Height);
        }
        for(int i=0;i<VisualTreeHelper.GetChildrenCount(visual);i++) {
            var child = VisualTreeHelper.GetChild(visual,i) as Visual;
            if(child!=null) Inspect(name,child,root);
        }
    }

    static void Render(string name, FrameworkElement root, int width, int height) {
        var size = new Size(width,height);
        root.Measure(size);
        root.Arrange(new Rect(size));
        root.UpdateLayout();
        Inspect(name,root,root);
        var target = new RenderTargetBitmap(width*3/2,height*3/2,144,144,PixelFormats.Pbgra32);
        target.Render(root);
        var encoder = new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(target));
        using(var stream=File.Create(Path.Combine(output,name+".png"))) encoder.Save(stream);
    }

    static BitmapSource Sample() {
        const int width=620, height=456;
        var bgra = new byte[width*height*4];
        for(int y=0;y<height;y++) for(int x=0;x<width;x++) {
            int i=4*(x+y*width);
            bgra[i]=150;
            bgra[i+1]=(byte)(80+(y+12)/5);
            bgra[i+2]=(byte)(50+(x+10)/5);
            bgra[i+3]=255;
        }
        return BitmapSource.Create(width,height,96,96,PixelFormats.Bgra32,null,bgra,width*4);
    }

    [STAThread]
    static void Main(string[] args) {
        Thread.CurrentThread.CurrentCulture=CultureInfo.InvariantCulture;
        Thread.CurrentThread.CurrentUICulture=CultureInfo.GetCultureInfo("zh-CN");
        pegline=Assembly.LoadFrom(args[0]);
        output=args[1];
        Directory.CreateDirectory(output);
        var sample=Sample();
        using(metrics=new StreamWriter(Path.Combine(output,"button-rects-dip.csv"),false,new System.Text.UTF8Encoding(true))) {
            metrics.WriteLine("scene,label,x,y,width,height");
            var editor=(Window)Construct("ImageEditor",sample,new Func<string>(delegate { throw new InvalidOperationException(); }));
            var root=(FrameworkElement)editor.Content;
            Render("editor",root,1120,760);
            Render("editor-minimum",root,720,520);
            editor.Close();
            // CardView.Step reads only the four Guid fields in Line. Bypass
            // its app constructor, which would restore user cards and timers.
            var model=FormatterServices.GetUninitializedObject(pegline.GetType("Pegline.Line",true));
            var item=Construct("Pegged",Path.Combine(output,"sample.png"),sample);
            var card=(FrameworkElement)Construct("CardView",item,model,155.0,null);
            var canvas=new Canvas();
            canvas.Children.Add(card);
            var step=card.GetType().GetMethod("Step");
            foreach(bool hover in new[]{false,true}) {
                if(hover) model.GetType().GetField("HoverId").SetValue(model,item.GetType().GetField("Id").GetValue(item));
                for(int frame=0;frame<180;frame++) step.Invoke(card,new object[]{1.0/60,310.0,36.0});
                Render(hover?"card-hover":"card-rest",canvas,310,250);
            }
        }
    }
}

using System;
using System.Collections.Generic;

// Physical pixels from the DWM capture. A white/black pair isolates the coverage
// of the native transparent window without assuming a wallpaper colour.
public sealed class DockScreenMetrics
{
    readonly byte[] rgb;
    public readonly int Width,Height;
    public DockScreenMetrics(byte[] bgrx,int width,int height) { rgb=bgrx;Width=width;Height=height; }
    public sealed class Box { public int X,Y,Width,Height,Pixels; }
    public Box Folder(bool vertical)
    {
        bool[] yellow=new bool[Width*Height];
        int length=vertical?Height:Width;
        for(int y=0;y<Height;y++) for(int x=0;x<Width;x++) {
            int axis=vertical?y:x;
            if(axis<length*.05 || axis>length*.48) continue;
            int index=(y*Width+x)*4;
            yellow[y*Width+x]=rgb[index+2]>=215 && rgb[index+1]>=132 && rgb[index+1]<=231 && rgb[index]<=78;
        }
        Box largest=new Box();
        var q=new Queue<int>();
        for(int i=0;i<yellow.Length;i++) {
            if(!yellow[i]) continue;
            yellow[i]=false; q.Enqueue(i);
            int left=Width,right=0,top=Height,bottom=0,count=0;
            while(q.Count>0) {
                int p=q.Dequeue(),x=p%Width,y=p/Width;
                left=Math.Min(left,x);right=Math.Max(right,x);top=Math.Min(top,y);bottom=Math.Max(bottom,y);count++;
                void Add(int k) { if(yellow[k]) { yellow[k]=false; q.Enqueue(k); } }
                if(x>0) Add(p-1); if(x+1<Width) Add(p+1); if(y>0) Add(p-Width); if(y+1<Height) Add(p+Width);
            }
            if(count>largest.Pixels) largest=new Box{X=left,Y=top,Width=right-left+1,Height=bottom-top+1,Pixels=count};
        }
        if(largest.Pixels<90 || largest.Width<12 || largest.Height<7) throw new InvalidOperationException("Could not recognise the yellow Explorer folder in the native Dock.");
        return largest;
    }
    int Index(int axis,int cross,string edge) {
        int x=edge=="bottom"?axis:edge=="left"?Width-1-cross:cross;
        int y=edge=="bottom"?cross:axis;
        return (y*Width+x)*4;
    }
    public sealed class Outline { public int Near,Far,First,Last; public double[] RadiusPx; public double[] FitMeanErrorPx; }
    public Outline FitOutline(DockScreenMetrics white,string edge) {
        int length=edge=="bottom"?Width:Height,depth=edge=="bottom"?Height:Width;
        bool Covered(int axis,int cross) {
            int i=Index(axis,cross,edge);
            return (white.rgb[i]-rgb[i])+(white.rgb[i+1]-rgb[i+1])+(white.rgb[i+2]-rgb[i+2])<3*128;
        }
        int near=0,far=depth-1,first=0,last=length-1;
        while(near<far && !Covered(length/2,near)) near++;
        while(far>near && !Covered(length/2,far)) far--;
        int center=(near+far)/2;
        while(first<last && !Covered(first,center)) first++;
        while(last>first && !Covered(last,center)) last--;
        if(far-near<20 || last-first<80) throw new InvalidOperationException("Matte difference could not isolate the plate.");
        var shape=new Outline {Near=near,Far=far,First=first,Last=last,RadiusPx=new double[4],FitMeanErrorPx=new double[4]};
        int limit=(far-near+1)/2;
        for(int corner=0;corner<4;corner++) {
            var inset=new int[limit];
            for(int y=0;y<limit;y++) {
                int cross=(corner&2)==0?near+y:far-y;
                int x=0;
                while(x<limit && !Covered((corner&1)==0?first+x:last-x,cross)) x++;
                inset[y]=x;
            }
            double bestError=double.MaxValue;
            for(double r=1;r<=limit;r+=.25) {
                double error=0;
                for(int y=0;y<limit;y++) {
                    double t=y+.5, expected=t>=r?0:r-Math.Sqrt(r*r-(r-t)*(r-t));
                    error+=Math.Abs(inset[y]-expected);
                }
                error/=limit;
                if(error<bestError) { bestError=error;shape.RadiusPx[corner]=r;shape.FitMeanErrorPx[corner]=Math.Round(error,2); }
            }
        }
        return shape;
    }
}

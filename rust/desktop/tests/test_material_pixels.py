"""Read synthetic WebGL framebuffer pixels, never a desktop or a real wallpaper.
Run: python rust/desktop/tests/test_material_pixels.py [path-to-chromium]
Requires Playwright + Chromium. Printed software-renderer results are not D3D.
"""
import hashlib
import json
import struct
import sys
import zlib
from pathlib import Path
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright

WEB = Path(__file__).resolve().parents[3] / "src/LiquidDesktop"
W, H = 144, 96
ID = "user-00000000000000000000000000000001"
ORIGIN = "https://material-fixture.invalid/"
HTML = b"""<!doctype html><canvas id="lens" style="width:144px;height:96px"></canvas>
<script src="glass-materials.js"></script><script src="glass-renderer.js"></script>
<script>
const msg=[];window.take=([theme,key,presets,scale=1,materialScale=1])=>{
 dispatchEvent(new CustomEvent('prism-preferences',{detail:{glassStyle:key,glassPresets:presets}}));
 const width=144*scale,height=96*scale,cards=panels.map(c=>({...c,x:c.x*scale,y:c.y*scale,w:c.w*scale,h:c.h*scale,r:c.r*scale}));
 send({type:'layout',width,height,cards,theme,paused:true,materialScale});
 // Force an immediate draw only after composing the changed scene/theme.
 send({type:'geometry',cards});
 const gl=lens.getContext('webgl'),bytes=new Uint8Array(width*height*4);
 gl.readPixels(0,0,width,height,gl.RGBA,gl.UNSIGNED_BYTE,bytes);
 const err=gl.getError();if(err)throw Error('WebGL error '+err);
 const errors=msg.filter(m=>m.startsWith('error:'));if(errors.length)throw Error(errors.join(';'));
 return Array.from(bytes);};
const panels=[{name:'Dock',x:16,y:12,w:112,h:72,r:20,continuous:true,fixedShape:true}];
PrismGlassRenderer(lens,m=>msg.push(m),f=>window.send=f);
send({type:'layout',width:144,height:96,cards:panels,theme:'Sky',paused:true});
</script>"""


def wallpaper():
    def chunk(t, data):
        return struct.pack(">I", len(data)) + t + data + struct.pack(">I", zlib.crc32(t+data))
    # A colorful gradient, discontinuities and alternating light/dark bands
    # give all three models textured input throughout the body and rim.
    rgb = bytearray()
    for y in range(H):
        rgb.append(0)
        for x in range(W):
            rgb.extend(((3*x+y)%256, (20 if (x//6+y//5)%2 else 210), (2*y+x)%256))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", W,H,8,2,0,0,0))
            + chunk(b"IDAT", zlib.compress(rgb)) + chunk(b"IEND", b""))


def main(browser):
    assets = {"": ("text/html", HTML), "wallpaper.png": ("image/png", wallpaper())}
    for file in ["glass-materials.js", "glass-renderer.js"]:
        assets[file] = ("text/javascript", (WEB/file).read_bytes())
    def route(r):
        if not r.request.url.startswith(ORIGIN):
            return r.abort()
        name = urlsplit(r.request.url).path.lstrip("/")
        if name not in assets:
            return r.fulfill(status=404)
        mime, body = assets[name]
        return r.fulfill(body=body, content_type=mime)
    page = browser.new_page(viewport={"width":W,"height":H})
    page.route("**/*", route)
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(ORIGIN)
    page.wait_for_function("msg.some(m=>m.startsWith('painted')||m.startsWith('error:'))")
    assert not errors, errors
    assert not page.evaluate("msg.filter(m=>m.startsWith('error:'))"), page.evaluate("msg")
    print("GPU:", page.evaluate("""(()=>{const g=lens.getContext('webgl'),e=g.getExtension('WEBGL_debug_renderer_info');return e?g.getParameter(e.UNMASKED_RENDERER_WEBGL):g.getParameter(g.RENDERER)})()"""))
    collapsed_models = []
    for theme in ["Sky", "Astro"]:
        def draw(key, presets=None):
            data = bytes(page.evaluate("args=>take(args)", [theme,key,presets or []]))
            def pixel(x,y):
                i=(x+y*W)*4
                return data[i:i+4]
            for x,y in [(0,0), (W-1,0), (0,H-1),(W-1,H-1)]:
                assert pixel(x,y)==bytes(4), f"{theme} {key}: transparent outside clip"
            assert pixel(W//2,H//2)[3] == 255
            return data
        builtins = {key:draw(key) for key in "ABCDEFGHIJ"}
        hashes = {k:hashlib.sha256(v).hexdigest()[:12] for k,v in builtins.items()}
        assert len(set(hashes.values())) == 10, f"{theme} material collapse: {hashes}"
        def custom(base, model=None):
            return draw(ID,[{"id":ID,"baseStyle":base,"parameters":{},**({"model":model} if model else {})}])
        for base in "IJ":
            assert custom(base)==builtins[base], f"{base} default alias changed"
        for base in "EJI":
            pearl=custom(base,"serpantinum")
            changed=sum(1 for i in range(0,len(pearl),4) if pearl[i:i+3]!=builtins[base][i:i+3])
            if changed<=64:
                collapsed_models.append(f"{theme}: {base}-derived Serpantinum ignored model; {changed} pixels changed")
            print(f"{theme} {base} -> Serpantinum: {changed} pixels changed")
        assert draw("I")==builtins["I"], f"{theme}: changes to a custom preset leaked into I"
        print(theme, json.dumps(hashes,sort_keys=True))
    # Control: same physical canvas, scene, style and fixed shape, omitting
    # the workbench's scale. Bilinearly sample at matching DIP pixel centers.
    # Grain is intentionally physical-pixel noise and is not scale invariant.
    for key in ["B", "E", "F", "I", "J"]:
        reference=bytes(page.evaluate("args=>take(args)", ["Sky",key,[],1,1]))
        for scale in [1.5, 2]:
            def error(material_scale):
                data=bytes(page.evaluate("args=>take(args)", ["Sky",key,[],scale,material_scale]))
                width=int(scale*W); total=0; n=0
                for y in range(20, H-20, 2):
                    for x in range(24, W-24, 2):
                        u=(x+.5)*scale-.5; v=(y+.5)*scale-.5
                        i,j=int(u),int(v); wx,wy=u-i,v-j
                        for c in range(3):
                            top=(1-wx)*data[(j*width+i)*4+c]+wx*data[(j*width+i+1)*4+c]
                            bottom=(1-wx)*data[((j+1)*width+i)*4+c]+wx*data[((j+1)*width+i+1)*4+c]
                            total+=abs(reference[(y*W+x)*4+c] - ((1-wy)*top+wy*bottom))
                            n+=1
                return total/n
            control, scaled = error(1), error(scale)
            print(f"{key} {scale}x mean RGB error vs 1x: legacy pixels {control:.3f}, workbench DIP {scaled:.3f}")
            if scaled >= control*.9:
                collapsed_models.append(f"{key} at {scale}x: workbench scale did not improve over physical legacy")
    assert not collapsed_models, "; ".join(collapsed_models)


if __name__ == "__main__":
    with sync_playwright() as pw:
        browser=pw.chromium.launch(executable_path=sys.argv[1] if sys.argv[1:] else None, headless=True,
            args=["--use-gl=angle","--use-angle=swiftshader","--enable-unsafe-swiftshader"])
        main(browser)
        browser.close()

function Initialize()
 local nativeSkin=SKIN
 local root=nativeSkin:GetVariable('Fixture')
 local source=nativeSkin:GetVariable('ProductionScript')
 local cases=assert(io.open(nativeSkin:GetVariable('Cases'),'r'))
 local report=assert(io.open(root..'legacy-dock.tsv','w'))
 local success,err=pcall(function()
  for input in cases:lines() do
   local values={}
   for field in input:gmatch('[^\t]+') do values[#values+1]=field end
   local id,left,top,width,height,dpi,margin,icon,pins,trash=unpack(values)
   left,top,width,height,dpi=tonumber(left),tonumber(top),tonumber(width),tonumber(height),tonumber(dpi)/96
   local vars={
    LiquidRoot=root,DockMonitorLeft=tostring(left),DockMonitorTop=tostring(top),
    DockMonitorWidth=tostring(width),DockMonitorHeight=tostring(height),DockPixelScale=tostring(dpi),
    DockOffset=margin,DockIconSize=icon,SCREENAREAWIDTH=tostring(width),SCREENAREAHEIGHT=tostring(height),
   }
   local options,window={},{}
   SKIN={GetVariable=function(_,key) return vars[key] end,Bang=function(_,command,meter,key,value)
    if command=='!SetVariable' then vars[meter]=key end
    if command=='!SetOption' then options[meter..'.'..key]=value end
    if command=='!Move' then window={meter,key} end
   end}
   local state=assert(io.open(root..'dock-state.txt','w'))
   for i=1,#pins do
    local key=(i==#pins and trash=='1') and 'trash' or 'p'..i
    state:write(key..'\tVGVzdA==\tVGVzdA==\t0\t0\t'..pins:sub(i,i)..'\t0\n')
   end
   state:close()
   dofile(source)
   Initialize()
   Update()
   local x=left+(window[1]-left)*dpi
   local y=top+(window[2]-top)*dpi
   for i=1,#items do
    local ix=x+tonumber(options['Icon'..i..'.X'])*dpi
    local iy=y+tonumber(options['Icon'..i..'.Y'])*dpi
    local pixels=tonumber(options['Icon'..i..'.W'])*dpi
    local hx=x+tonumber(options['Hit'..i..'.X'])*dpi
    local hw=tonumber(options['Hit'..i..'.Shape']:match('^Rectangle 0,0,([^,]+)'))*dpi
    report:write(string.format('%s\t%d\t%.8f\t%.8f\t%.8f\t%.8f\t%.8f\t%.8f\t%.8f\t%.8f\t%.8f\t%.8f\n',
      id,i,x,y,x+tonumber(vars.DockWidth)*dpi,y+104*dpi,ix,iy,ix+pixels,iy+pixels,hx,hx+hw))
   end
  end
 end)
 cases:close()
 report:write(success and 'DONE\n' or 'ERROR '..tostring(err)..'\n')
 report:close()
 SKIN=nativeSkin
 Update=function() return 0 end
end

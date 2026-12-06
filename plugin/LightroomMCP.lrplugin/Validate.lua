local J=require 'JSON'
local U=require 'Util'
local V={}
local function length(v) local _,n=v:gsub('[^\128-\191]','');return n end
function V.schema(s,v,path,depth)
    path=path or 'arguments';depth=depth or 0
    U.check(depth<=32,'INVALID_ARGUMENT',path..' is too deep')
    if s['not'] then U.check(not pcall(V.schema,s['not'],v,path,depth+1),'INVALID_ARGUMENT',path..' combines incompatible fields') end
    if s.anyOf then
        local passed=false
        for _,variant in ipairs(s.anyOf) do if pcall(V.schema,variant,v,path,depth+1) then passed=true;break end end
        U.check(passed,'INVALID_ARGUMENT',path..' does not match allowed alternatives')
    end
    local t=s.type
    local isArray=J.isArray(v) or (type(v)=='table' and v[1]~=nil)
    if t then
        local valid=(t=='object' and type(v)=='table' and v~=J.null and not isArray)
            or (t=='array' and type(v)=='table' and v~=J.null and isArray)
            or (t=='integer' and type(v)=='number' and v%1==0)
            or (t=='number' and type(v)=='number') or (t=='string' and type(v)=='string') or (t=='boolean' and type(v)=='boolean')
        U.check(valid,'INVALID_ARGUMENT',path..' must be '..t)
    end
    if s.enum then local found=false;for _,x in ipairs(s.enum) do if U.equal(x,v) then found=true end end;U.check(found,'INVALID_ARGUMENT',path..' is not an allowed value') end
    if type(v)=='table' and v~=J.null and not isArray then
        for _,k in ipairs(s.required or {}) do U.check(v[k]~=nil,'INVALID_ARGUMENT',path..'.'..k..' is required') end
        local count=0
        for k,x in pairs(v) do
            count=count+1
            if s.properties and s.properties[k] then V.schema(s.properties[k],x,path..'.'..k,depth+1)
            else U.check(s.additionalProperties~=false,'INVALID_ARGUMENT','Unknown field '..path..'.'..k) end
        end
        U.check(not s.minProperties or count>=s.minProperties,'INVALID_ARGUMENT',path..' is empty')
    elseif isArray then
        U.check(not s.minItems or #v>=s.minItems,'INVALID_ARGUMENT',path..' has too few items')
        U.check(not s.maxItems or #v<=s.maxItems,'INVALID_ARGUMENT',path..' has too many items')
        local seen={}
        for i,x in ipairs(v) do
            if s.items then V.schema(s.items,x,path..'['..i..']',depth+1) end
            if s.uniqueItems then local key=J.encode(x);U.check(not seen[key],'INVALID_ARGUMENT',path..' contains duplicates');seen[key]=true end
        end
    elseif type(v)=='string' then
        local n=length(v);U.check(not s.minLength or n>=s.minLength,'INVALID_ARGUMENT',path..' is too short');U.check(not s.maxLength or n<=s.maxLength,'INVALID_ARGUMENT',path..' is too long')
    elseif type(v)=='number' then
        U.check(v==v and v~=math.huge and v~=-math.huge,'INVALID_ARGUMENT',path..' is not finite')
        U.check(not s.minimum or v>=s.minimum,'INVALID_ARGUMENT',path..' is below minimum');U.check(not s.maximum or v<=s.maximum,'INVALID_ARGUMENT',path..' exceeds maximum')
    end
end
function V.curves(settings)
    for k,v in pairs(settings) do
        if k:match('^ToneCurvePV2012') then
            U.check(#v>=4 and #v%2==0 and v[1]==0 and v[#v-1]==255,'INVALID_CURVE',k..' requires x,y pairs with endpoints x=0 and x=255')
            for i=3,#v,2 do U.check(v[i]>v[i-2],'INVALID_CURVE',k..' x coordinates must strictly increase') end
        end
    end
end
function V.edit(current,settings)
    V.curves(settings)
    if settings.Temperature and current.Temperature then
        local relative=current.Temperature<1000
        U.check(relative==(settings.Temperature<1000),'INVALID_WHITE_BALANCE','Temperature must use the current photo\'s relative/Kelvin representation')
    end
    local l=settings.CropLeft or current.CropLeft or 0;local r=settings.CropRight or current.CropRight or 1
    local t=settings.CropTop or current.CropTop or 0;local b=settings.CropBottom or current.CropBottom or 1
    U.check(l<r and t<b,'INVALID_CROP','Crop must have positive width and height')
    local a=settings.ParametricShadowSplit or current.ParametricShadowSplit or 25
    local m=settings.ParametricMidtoneSplit or current.ParametricMidtoneSplit or 50
    local z=settings.ParametricHighlightSplit or current.ParametricHighlightSplit or 75
    U.check(a<m and m<z,'INVALID_TONE_SPLITS','Parametric split points must increase')
    for _,color in ipairs({'Purple','Green'}) do
        local lo=settings['Defringe'..color..'HueLo'] or current['Defringe'..color..'HueLo']
        local hi=settings['Defringe'..color..'HueHi'] or current['Defringe'..color..'HueHi']
        U.check(not lo or not hi or lo<hi,'INVALID_DEFRINGE','Defringe'..color..'HueLo must be below Defringe'..color..'HueHi')
    end
end
return V

local J=require 'JSON'
local U={}
-- The plug-in release. Keep equal to VERSION in Info.lua (checked by the Rust tests).
U.VERSION='1.1.0'
-- Lightroom Classic version at least major.minor; false where versionTable is absent.
function U.atLeast(major,minor)
    local App=import 'LrApplication'
    local v=App.versionTable and App.versionTable() or {};local a,b=tonumber(v.major) or 0,tonumber(v.minor) or 0
    return a>major or (a==major and b>=(minor or 0))
end
function U.fail(code,message) error(code..': '..message,0) end
function U.check(ok,code,message) if not ok then U.fail(code,message) end end
function U.clone(v,depth)
    depth=depth or 0;U.check(depth<=28,'VALUE_TOO_DEEP','Settings nesting exceeds limit')
    if v==J.null then return J.null end
    if type(v)~='table' then U.check(type(v)~='function' and type(v)~='userdata' and type(v)~='thread','UNSUPPORTED_VALUE','SDK returned non-serializable data');return v end
    local o=(J.isArray(v) or v[1]~=nil) and J.array() or {}
    for k,x in pairs(v) do o[k]=U.clone(x,depth+1) end;return o
end
-- JSON array tags belong on the wire only. Lightroom's native Develop APIs
-- expect ordinary Lua tables, including nested point-curve arrays.
function U.sdk(v)
    local value=U.clone(v)
    local function plain(item)
        U.check(item~=J.null,'UNSUPPORTED_VALUE','JSON null cannot be passed to a Lightroom settings API')
        if type(item)=='table' then
            setmetatable(item,nil)
            for _,child in pairs(item) do plain(child) end
        end
    end
    plain(value);return value
end
local volatile={MaskID=true,CorrectionID=true}
-- tolerance applies to top-level numbers only (default 1e-7).
function U.equal(a,b,tolerance)
    if a==b then return true end
    if type(a)~=type(b) then return false end
    if type(a)=='number' then return math.abs(a-b)<(tolerance or 1e-7) end
    if type(a)~='table' or a==J.null or b==J.null then return false end
    for k,v in pairs(a) do if not volatile[k] and not U.equal(v,b[k]) then return false end end
    for k in pairs(b) do if not volatile[k] and a[k]==nil then return false end end
    return true
end
function U.expect(current,expected)
    if not expected then return end
    for k,v in pairs(expected) do U.check(volatile[k] or U.equal(current[k],v),'STALE_EDIT','Develop setting changed: '..tostring(k)) end
end
-- Keys whose value differs, with the new value. Nested values other than flat
-- number lists (look tables, mask lists) are reported by name only. Keys that
-- Lightroom stops reporting (legacy keys, colour keys of a B&W photo) are not
-- changes and never appear as null.
function U.changed(before,after)
    local out={}
    local function bulky(v)
        if type(v)~='table' then return false end
        for _,x in pairs(v) do if type(x)~='number' then return true end end
        return false
    end
    for k,v in pairs(after) do if v~=J.null and not U.equal(before[k],v) then out[k]=bulky(v) and '(nested)' or U.clone(v) end end
    return out
end
-- Rows that differ only by photo_ref become one entry listing every photo.
function U.group(rows)
    local out,index=J.array(),{}
    for _,row in ipairs(rows) do
        local rest={};for k,v in pairs(row) do if k~='photo_ref' then rest[k]=v end end
        local key=J.encode(rest);local entry=index[key]
        if not entry then entry=rest;entry.photos=J.array();index[key]=entry;out[#out+1]=entry end
        entry.photos[#entry.photos+1]=row.photo_ref
    end
    return out
end
-- Values every row shares (top-level and inside nested) move to one common
-- table, so a batch never repeats, say, the same profile or curves per photo.
function U.hoist(rows,nested)
    if #rows<2 then return nil end
    local common={}
    local function shared(get)
        local first=get(rows[1]);if first==nil then return nil end
        for i=2,#rows do if not U.equal(get(rows[i]),first) then return nil end end
        return first
    end
    for k in pairs(rows[1]) do
        if k~=nested and k~='photo_ref' and k~='photos' and k~='status' and k~='message' then
            local v=shared(function(r)return r[k]end)
            if v~=nil then common[k]=v;for _,r in ipairs(rows) do r[k]=nil end end
        end
    end
    if type(rows[1][nested])=='table' then
        local inner={}
        for k in pairs(rows[1][nested]) do
            local v=shared(function(r)return type(r[nested])=='table' and r[nested][k] or nil end)
            if v~=nil then inner[k]=v end
        end
        for k in pairs(inner) do for _,r in ipairs(rows) do r[nested][k]=nil end end
        if next(inner) then common[nested]=inner end
    end
    return next(common) and common or nil
end
-- Results omit nulls, empty lists and false defaults. Values inside these keys
-- are data (Develop values, exact spot/geometry preconditions) and stay intact.
U.OPAQUE={settings=true,changed=true,expected_settings=true,develop=true,develop_settings=true,edit_preferences=true,values=true,spot=true,expected_spot=true,
    geometry=true,expected_geometry=true,mask=true,ranges=true,differences=true,effects=true,lightroom_version=true,exif_raw=true}
-- A handler marks a result table whose false values and empty tables carry meaning.
U.KEPT=setmetatable({},{__mode='k'})
function U.keep(t)U.KEPT[t]=true;return t end
function U.prune(v)
    if type(v)~='table' or v==J.null or U.KEPT[v] then return v end
    if J.isArray(v) or v[1]~=nil then for _,x in ipairs(v) do U.prune(x) end;return v end
    for k,x in pairs(v) do
        if x==J.null or x==false or (J.isArray(x) and #x==0) then v[k]=nil
        elseif not U.OPAQUE[k] then U.prune(x) end
    end
    return v
end
function U.page(items,args)
    local offset,limit=args.offset or 0,args.limit or 100
    local out=J.array();for i=offset+1,math.min(#items,offset+limit) do out[#out+1]=items[i] end
    return out,{offset=offset,limit=limit,total=#items,has_more=offset+limit<#items}
end
function U.leaf(name)
    U.check(type(name)=='string' and name~='' and name~='.' and name~='..' and not name:find('[/\\%z\1-\31]'),'INVALID_FILENAME','Expected one filename, not a path');return name
end
function U.read(path,limit)
    local f,e=io.open(path,'rb');U.check(f,'FILE_READ_FAILED',e or 'Cannot open file')
    local data=f:read((limit or 8*1024*1024)+1) or ''; f:close();U.check(#data<=(limit or 8*1024*1024),'FILE_TOO_LARGE','File exceeds limit');return data
end
function U.atomicStream(path,producer)
    local F=import 'LrFileUtils';local UUID=import 'LrUUID';local Tasks=import 'LrTasks'
    U.check(not F.exists(path),'FILE_EXISTS','Refusing to overwrite file')
    local tmp=path..'.'..UUID.generateUUID()..'.tmp'
    local f,e=io.open(tmp,'wb');U.check(f,'FILE_WRITE_FAILED',e or 'Cannot create file')
    local total=0
    local ok,err=Tasks.pcall(function()producer(function(bytes)
        total=total+#bytes
        U.check(total<=256*1024*1024,'EXPORT_TOO_LARGE','Metadata export exceeds 256 MiB')
        local success,message=f:write(bytes);U.check(success,'FILE_WRITE_FAILED',message or 'Write failed')
    end)end)
    local closed=f:close()
    if not ok or not closed then F.delete(tmp);if not ok then error(err,0) end;U.fail('FILE_WRITE_FAILED','Close failed') end
    -- SDK move publishes only after all chunks are complete; Rust finalizes replacements.
    local moved,message=F.move(tmp,path)
    if not moved then F.delete(tmp);U.fail('FILE_WRITE_FAILED',message or 'Atomic rename failed') end
    return total
end
function U.atomic(path,bytes,replace)return U.atomicStream(path,function(write)write(bytes)end)end
return U

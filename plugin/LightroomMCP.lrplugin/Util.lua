local J=require 'JSON'
local U={}
-- The plug-in release. Keep equal to VERSION in Info.lua (checked by the Rust tests).
U.VERSION='1.0.0'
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
function U.equal(a,b)
    if a==b then return true end
    if type(a)~=type(b) then return false end
    if type(a)=='number' then return math.abs(a-b)<1e-7 end
    if type(a)~='table' or a==J.null or b==J.null then return false end
    for k,v in pairs(a) do if not volatile[k] and not U.equal(v,b[k]) then return false end end
    for k in pairs(b) do if not volatile[k] and a[k]==nil then return false end end
    return true
end
function U.expect(current,expected)
    if not expected then return end
    for k,v in pairs(expected) do U.check(volatile[k] or U.equal(current[k],v),'STALE_EDIT','Develop setting changed: '..tostring(k)) end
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

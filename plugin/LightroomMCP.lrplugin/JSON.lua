-- Small non-executable JSON codec. No load/loadstring; duplicate keys are rejected.
-- Empty arrays are tagged so [] never turns into {} on the wire.
local J = {}
local arrayMT = { __json_array = true }
J.null = setmetatable({}, { __json_null = true })
function J.array(t) return setmetatable(t or {}, arrayMT) end
function J.isArray(t) return type(t)=='table' and getmetatable(t)==arrayMT end
local function utf8(n)
    assert(n>=0 and n<=0x10ffff and not (n>=0xd800 and n<=0xdfff), 'Invalid Unicode scalar')
    if n<128 then return string.char(n) end
    if n<2048 then return string.char(192+math.floor(n/64),128+n%64) end
    if n<65536 then return string.char(224+math.floor(n/4096),128+math.floor(n/64)%64,128+n%64) end
    return string.char(240+math.floor(n/262144),128+math.floor(n/4096)%64,128+math.floor(n/64)%64,128+n%64)
end
function J.decode(s)
    assert(type(s)=='string' and #s<=8*1024*1024,'Invalid/oversized JSON')
    local i,n=1,#s
    local function ws() while i<=n and s:sub(i,i):match('[ \t\r\n]') do i=i+1 end end
    local function quoted()
        assert(s:sub(i,i)=='"','Expected string'); i=i+1
        local out={}
        while i<=n do
            local c=s:sub(i,i);i=i+1
            if c=='"' then return table.concat(out) end
            if c=='\\' then
                local e=s:sub(i,i);i=i+1
                local escapes={['"']='"',['\\']='\\',['/']='/',b='\b',f='\f',n='\n',r='\r',t='\t'}
                if escapes[e] then out[#out+1]=escapes[e]
                elseif e=='u' then
                    local h=s:sub(i,i+3);assert(#h==4 and h:match('^%x%x%x%x$'),'Invalid Unicode escape');i=i+4
                    local cp=tonumber(h,16)
                    if cp>=0xd800 and cp<=0xdbff then
                        assert(s:sub(i,i+1)=='\\u','Missing low surrogate');i=i+2
                        h=s:sub(i,i+3);assert(h:match('^%x%x%x%x$'),'Invalid low surrogate');i=i+4
                        local low=tonumber(h,16);assert(low>=0xdc00 and low<=0xdfff,'Invalid low surrogate')
                        cp=0x10000+(cp-0xd800)*1024+low-0xdc00
                    end
                    out[#out+1]=utf8(cp)
                else error('Invalid escape') end
            else assert(c:byte()>=32,'Unescaped control character');out[#out+1]=c end
        end
        error('Unterminated string')
    end
    local value
    value=function(depth)
        assert(depth<=32,'JSON nesting limit');ws();local c=s:sub(i,i)
        if c=='"' then return quoted() end
        if c=='{' then
            i=i+1;ws();local out={};if s:sub(i,i)=='}' then i=i+1;return out end
            while true do
                ws();local k=quoted();assert(out[k]==nil,'Duplicate JSON key');ws();assert(s:sub(i,i)==':','Expected colon');i=i+1
                out[k]=value(depth+1);ws();c=s:sub(i,i);i=i+1
                if c=='}' then return out end
                assert(c==',','Expected comma');ws();assert(s:sub(i,i)~='}','Trailing comma')
            end
        end
        if c=='[' then
            i=i+1;ws();local out=J.array();if s:sub(i,i)==']' then i=i+1;return out end
            while true do
                out[#out+1]=value(depth+1);ws();c=s:sub(i,i);i=i+1
                if c==']' then return out end
                assert(c==',','Expected comma');ws();assert(s:sub(i,i)~=']','Trailing comma')
            end
        end
        for text,v in pairs({['true']=true,['false']=false,['null']=J.null}) do
            if s:sub(i,i+#text-1)==text then i=i+#text;return v end
        end
        local start=i
        if s:sub(i,i)=='-' then i=i+1 end
        if s:sub(i,i)=='0' then i=i+1
        else assert(s:sub(i,i):match('[1-9]'),'Expected value');repeat i=i+1 until not s:sub(i,i):match('%d') end
        if s:sub(i,i)=='.' then i=i+1;assert(s:sub(i,i):match('%d'),'Invalid fraction');repeat i=i+1 until not s:sub(i,i):match('%d') end
        if s:sub(i,i):match('[eE]') then
            i=i+1;if s:sub(i,i):match('[+-]') then i=i+1 end
            assert(s:sub(i,i):match('%d'),'Invalid exponent');repeat i=i+1 until not s:sub(i,i):match('%d')
        end
        local num=tonumber(s:sub(start,i-1));assert(num and num==num and num~=math.huge and num~=-math.huge,'Non-finite number');return num
    end
    local result=value(0);ws();assert(i>n,'Trailing JSON data');return result
end
function J.encode(root)
    local seen={}
    local function quote(s)
        return '"'..s:gsub('[%z\1-\31\\"]',function(c)
            local map={['"']='\\"',['\\']='\\\\',['\n']='\\n',['\r']='\\r',['\t']='\\t'}
            return map[c] or string.format('\\u%04x',c:byte())
        end)..'"'
    end
    local function encode(v,depth)
        assert(depth<=32,'JSON nesting limit')
        if v==J.null or v==nil then return 'null' end
        if type(v)=='boolean' then return v and 'true' or 'false' end
        if type(v)=='string' then return quote(v) end
        if type(v)=='number' then
            assert(v==v and v~=math.huge and v~=-math.huge,'Non-finite number')
            -- Shortest form that reads back exactly: 0.35, not 0.34999999999999998.
            local text=string.format('%.15g',v)
            if tonumber(text)~=v then text=string.format('%.17g',v) end
            return text
        end
        assert(type(v)=='table','Non-JSON value');assert(not seen[v],'Cyclic JSON value');seen[v]=true
        local out={};local isArray=J.isArray(v) or v[1]~=nil
        if isArray then
            local count=0;for k in pairs(v) do assert(type(k)=='number' and k%1==0 and k>=1 and k<=#v,'Sparse/mixed array');count=count+1 end
            assert(count==#v,'Sparse array');for _,x in ipairs(v) do out[#out+1]=encode(x,depth+1) end
            seen[v]=nil;return '['..table.concat(out,',')..']'
        end
        local keys={};for k in pairs(v) do assert(type(k)=='string','Non-string object key');keys[#keys+1]=k end;table.sort(keys)
        for _,k in ipairs(keys) do out[#out+1]=quote(k)..':'..encode(v[k],depth+1) end
        seen[v]=nil;return '{'..table.concat(out,',')..'}'
    end
    return encode(root,0)
end
return J

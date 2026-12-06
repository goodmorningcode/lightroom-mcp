local U=require 'Util'
local String=import 'LrStringUtils'
local P={}
function P.windows()return WIN_ENV==true end
function P.absolute(path)
    if type(path)~='string' or path=='' or path:find('[%z\1-\31]') then return false end
    if P.windows() then
        return path:match('^%a:[/\\]')~=nil or path:match('^[/\\][/\\][^/\\]+[/\\][^/\\]+')~=nil
    end
    return path:sub(1,1)=='/'
end
function P.validate(path)
    U.check(P.absolute(path),'INVALID_PATH','Use an absolute native path')
    local normalized=P.windows() and path:gsub('\\','/') or path
    U.check(not normalized:match('/%.%./') and not normalized:match('/%.%.$') and not normalized:match('/%./') and not normalized:match('/%.$'),'INVALID_PATH','Dot path segments are not accepted')
    if P.windows() then
        U.check(not normalized:match('^//[%.%?]/'),'INVALID_PATH','Device/extended-length paths are not accepted by the SDK bridge')
        local tail=normalized:gsub('^%a:','')
        U.check(not tail:find(':',1,true),'INVALID_PATH','Alternate data streams are not permitted')
        for part in tail:gmatch('[^/]+') do
            local base=part:match('^([^%.]+)') or part;base=base:upper()
            U.check(not part:find('[<>"|%?%*]') and not part:match('[%. ]$') and base~='CON' and base~='PRN' and base~='AUX' and base~='NUL' and not base:match('^COM[1-9]$') and not base:match('^LPT[1-9]$'),'INVALID_PATH','Invalid/reserved Windows path component')
        end
    end
    return path
end
function P.key(path)
    P.validate(path)
    if P.windows() then return String.lower((path:gsub('\\','/'))) end
    return path
end
function P.leaf(path)return path:match(P.windows() and '[^/\\]+$' or '[^/]+$')end
return P

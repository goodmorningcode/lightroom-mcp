-- Bounded SDK crossings; unsupported keys are isolated without losing other values.
local Tasks=import 'LrTasks'
local B={chunkSize=100}
function B.read(c,photos,keys,formatted)
    local values,errors={},{}
    local batch=formatted and 'batchGetFormattedMetadata' or 'batchGetRawMetadata'
    local getter=formatted and 'getFormattedMetadata' or 'getRawMetadata'
    for _,p in ipairs(photos) do values[p]={};errors[p]={} end
    local function read(group,fields)
        if #fields==0 then return end
        local ok,result=Tasks.pcall(function()return c[batch](c,group,fields)end)
        if ok then
            for _,p in ipairs(group) do for _,key in ipairs(fields) do values[p][key]=(result[p] or {})[key] end end
        elseif #fields>1 then
            local left,right={},{}
            for i,key in ipairs(fields) do local dest=i<=math.floor(#fields/2) and left or right;dest[#dest+1]=key end
            read(group,left);read(group,right)
        else
            local key=fields[1]
            for _,p in ipairs(group) do
                local good,value=Tasks.pcall(function()return p[getter](p,key)end)
                if good then values[p][key]=value else errors[p][key]=true end
            end
        end
    end
    for first=1,#photos,B.chunkSize do
        local group={};for i=first,math.min(#photos,first+B.chunkSize-1) do group[#group+1]=photos[i] end
        read(group,keys)
    end
    return values,errors
end
return B

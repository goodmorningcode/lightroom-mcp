local C=require 'Catalog'
local K=require 'Keywords'
local U=require 'Util'
local J=require 'JSON'
local M={}
local Fields=require 'MetadataFields'
local descriptive=Fields.iptc
local location=Fields.location
local Tasks=import 'LrTasks'
local Bulk=require 'BulkMetadata'
function M.photo(c,p,options,data)
    options=options or {}
    if not data then return M.readMany(c,{p},options)[1] end
    local out={photo_ref=C.ref(c,p),
        metadata={},exif={},exif_raw={},iptc={},keywords=J.array(),location={},
        unavailable_fields=J.array(),unsupported_fields=J.array()}
    -- Files keep complete state; tool results carry the compact Develop summary.
    if options.include_develop~=false then
        local settings=p:getDevelopSettings()
        if options.full_develop then out.develop_settings=U.clone(settings) else out.develop=require('Develop').compact(settings) end
    end
    local function read(method,key,group)
        local formatted=method=='getFormattedMetadata'
        local value=(formatted and data.formatted or data.raw)[p][key]
        local ok=not (formatted and data.formattedErrors or data.rawErrors)[p][key]
        if not ok then out.unsupported_fields[#out.unsupported_fields+1]=group..'.'..key;return J.null end
        if value==nil then out.unavailable_fields[#out.unavailable_fields+1]=group..'.'..key;return J.null end
        return U.clone(value)
    end
    for _,key in ipairs(Fields.raw) do
        local value=read('getRawMetadata',key,'raw');out.exif_raw[key]=value
        -- Preserve v0.1 metadata aliases; formatted EXIF values below take precedence.
        out.metadata[key]=value
    end
    out.metadata.rating=out.metadata.rating==J.null and 0 or out.metadata.rating
    for _,key in ipairs(Fields.exif) do
        local value=read('getFormattedMetadata',key,'exif');out.exif[key]=value;out.metadata[key]=value
    end
    out.exif.fileFormat=out.exif_raw.fileFormat
    for _,key in ipairs({'fileName','copyName','copyrightState','label'}) do out.metadata[key]=read('getFormattedMetadata',key,'formatted') end
    for field,key in pairs(descriptive) do
        local value=read('getFormattedMetadata',key,'iptc');out.iptc[field]=value;out.metadata[field]=value
    end
    out.iptc.copyright_state=out.metadata.copyrightState
    for field,key in pairs(location) do local value=read('getFormattedMetadata',key,'iptc');out.location[field]=value;out.iptc[field]=value end
    if data.rawErrors[p].keywords then out.unsupported_fields[#out.unsupported_fields+1]='raw.keywords' end
    for _,keyword in ipairs(data.raw[p].keywords or {}) do out.keywords[#out.keywords+1]=K.path(keyword) end
    table.sort(out.keywords);out.iptc.keyword_paths=U.clone(out.keywords)
    table.sort(out.unavailable_fields);table.sort(out.unsupported_fields)
    out.metadata_scope='Lightroom catalog SDK; formatted values are localized. Raw timestamps use the Adobe/Cocoa epoch (2001-01-01), not Unix. Missing values are null.'
    return out
end
function M.readMany(c,photos,options)
    options=options or {};local profile=options.profile or 'full'
    if profile=='summary' then return (C.rows(c,photos,options.fields or (options.full_develop and C.ROW_FIELDS))) end
    if profile=='labels' then
        local raw=Bulk.read(c,photos,{'rating','pickStatus','colorNameForLabel'})
        local formatted=Bulk.read(c,photos,{'label'},true);local out=J.array()
        for _,p in ipairs(photos) do local r=raw[p];out[#out+1]={photo_ref=C.ref(c,p),rating=r.rating or 0,flag=r.pickStatus or 0,color=r.colorNameForLabel or 'none',label=formatted[p].label or ''} end
        return out
    end
    local rawKeys={};for _,key in ipairs(Fields.raw) do rawKeys[#rawKeys+1]=key end;rawKeys[#rawKeys+1]='keywords'
    local keys,seen={},{}
    local function add(key)if not seen[key] then seen[key]=true;keys[#keys+1]=key end end
    for _,key in ipairs(Fields.exif) do add(key) end
    for _,key in ipairs({'fileName','copyName','copyrightState','label'}) do add(key) end
    for _,key in pairs(descriptive) do add(key) end
    for _,key in pairs(location) do add(key) end
    local data={};data.raw,data.rawErrors=Bulk.read(c,photos,rawKeys)
    data.formatted,data.formattedErrors=Bulk.read(c,photos,keys,true)
    local out=J.array();for _,p in ipairs(photos) do out[#out+1]=M.photo(c,p,options,data) end;return out
end
function M.get(a) local c=C.active(a);return M.readMany(c,{C.resolve(c,a.photo_id)},a)[1] end
function M.patch(a,kind)
    local c=C.active(a);local photos=C.many(c,a.photo_ids);local changes={};local fields=J.array()
    for arg,key in pairs(kind=='location' and location or descriptive) do if a[arg]~=nil then changes[key]=a[arg];fields[#fields+1]=arg end end
    U.check(#fields>0,'INVALID_ARGUMENT','Provide at least one field to change');table.sort(fields)
    C.write(c,'Update photo metadata',function()for _,p in ipairs(photos) do for key,value in pairs(changes) do p:setRawMetadata(key,value) end end end)
    local result=J.array()
    for _,p in ipairs(photos) do local values={};for key in pairs(changes) do values[key]=p:getFormattedMetadata(key) or '' end;result[#result+1]={photo_ref=C.ref(c,p),values=values} end
    return {updated=#photos,fields=fields,photos=result}
end
function M.gps(a)
    U.check(not(a.altitude~=nil and a.clear_altitude),'INVALID_ARGUMENT','Cannot set and clear altitude together')
    local c=C.active(a);local photos=C.many(c,a.photo_ids)
    C.write(c,'Update GPS',function()for _,p in ipairs(photos) do
        p:setRawMetadata('gps',{latitude=a.latitude,longitude=a.longitude})
        if a.altitude~=nil then p:setRawMetadata('gpsAltitude',a.altitude) elseif a.clear_altitude then p:setRawMetadata('gpsAltitude',nil) end
    end end)
    local result=J.array();for _,p in ipairs(photos) do result[#result+1]={photo_ref=C.ref(c,p),gps=U.clone(p:getRawMetadata('gps')),altitude=p:getRawMetadata('gpsAltitude') or J.null} end
    return {updated=#photos,photos=result}
end
local function setLabel(a,key,value,label)
    local c=C.active(a);local photos=C.many(c,a.photo_ids)
    local before,errors=Bulk.read(c,photos,{key});local changed={}
    for _,p in ipairs(photos) do U.check(not errors[p][key],'METADATA_UNAVAILABLE','Cannot read '..key..' before write');if (before[p][key] or 0)~=value then changed[#changed+1]=p end end
    if #changed>0 then C.write(c,label,function()for _,p in ipairs(changed) do
        local sdkValue=value;if key=='rating' and value==0 then sdkValue=nil end
        p:setRawMetadata(key,sdkValue)
    end end) end
    local actual,readErrors=Bulk.read(c,photos,{key})
    for _,p in ipairs(photos) do U.check(not readErrors[p][key] and (actual[p][key] or 0)==value,'METADATA_READBACK_UNCERTAIN','Could not verify '..key..'; inspect before retrying') end
    return {updated=#photos,changed=#changed,unchanged=#photos-#changed,photos=(C.rows(c,photos))}
end
function M.rating(a)return setLabel(a,'rating',a.rating,'Set photo ratings')end
function M.flag(a)return setLabel(a,'pickStatus',({pick=1,reject=-1,none=0})[a.flag],'Set photo flags')end
function M.colorLabel(a)
    local c=C.active(a);local photos=C.many(c,a.photo_ids)
    C.write(c,'Set photo color labels',function()for _,p in ipairs(photos) do
        -- Clear the label text; a literal "none" can become a custom white label.
        if a.color=='none' then p:setRawMetadata('label','') else p:setRawMetadata('colorNameForLabel',a.color) end
    end end)
    local formatted=c:batchGetFormattedMetadata(photos,{'label'})
    local raw=c:batchGetRawMetadata(photos,{'colorNameForLabel'})
    local result=J.array()
    for _,p in ipairs(photos) do
        local label=(formatted[p] or {}).label or ''
        local color=(raw[p] or {}).colorNameForLabel
        if label=='' then color='none' end
        U.check(color==a.color,'COLOR_LABEL_READBACK_MISMATCH','Color label was not confirmed; inspect photo metadata before retrying')
        result[#result+1]={photo_ref=C.ref(c,p),color=color,label=label}
    end
    return {updated=#photos,photos=result}
end
return M

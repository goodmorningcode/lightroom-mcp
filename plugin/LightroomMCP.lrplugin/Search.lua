local C=require 'Catalog'
local J=require 'JSON'
local U=require 'Util'
local UUID=import 'LrUUID'
local S={}
local queries={}
-- Frozen membership lives long enough for a whole editing task.
local LIFETIME=3600
local function remember(catalogId,photos,kind,target)
    local t=os.time();local count=0
    for k,v in pairs(queries) do if t-v.time>LIFETIME or v.catalog_id~=catalogId then queries[k]=nil else count=count+1 end end
    if count>=8 then local old,oldTime;for k,v in pairs(queries) do if not oldTime or v.time<oldTime then old,oldTime=k,v.time end end;queries[old]=nil end
    U.check(#photos<=100000,'QUERY_TOO_LARGE','Narrow scope; query snapshots are limited to 100,000 photos')
    local frozen={};for i,p in ipairs(photos) do frozen[i]=p end
    local qid=UUID.generateUUID();local query={id=qid,catalog_id=catalogId,time=t,photos=frozen,kind=kind,target=target}
    queries[qid]=query;return query
end
local function continuation(a,id,kind)
    local query=queries[a.query_id]
    U.check(query and query.catalog_id==id and os.time()-query.time<=LIFETIME and query.kind==kind,'QUERY_EXPIRED','Start a new query; membership expired, belongs to another tool, or catalog changed')
    return query
end
local function dates(s)
    if not s then return end
    local y,m,d=s:match('^(%d%d%d%d)%-(%d%d)%-(%d%d)$');y,m,d=tonumber(y),tonumber(m),tonumber(d)
    U.check(y and y>=1900 and m>=1 and m<=12 and d>=1 and d<=31,'INVALID_DATE','Dates use YYYY-MM-DD, year >= 1900')
    local n=os.time({year=y,month=m,day=d,hour=12});U.check(os.date('%Y-%m-%d',n)==s,'INVALID_DATE','Invalid calendar date');return n
end
local FILTERS={'filename','keywords','rating','min_rating','start_date','end_date','scope','camera','lens','iso','focal_length','aperture','shutter','flag','color_label','edited','file_type','virtual_copy','folder','include_subfolders','collection_id','text'}
local FLAGS={pick=1,reject=-1,none=0}
local LABELS={red=1,yellow=2,green=3,blue=4,purple=5,none='none'}
local FORMATS={raw='RAW',dng='DNG',jpeg='JPG',tiff='TIFF',heic='HEIC',psd='PSD',video='VIDEO'}
local function range(desc,criteria,r)
    if not r then return end
    U.check(not(r.min and r.max) or r.min<=r.max,'INVALID_RANGE',criteria..' min must not exceed max')
    if r.min then desc[#desc+1]={criteria=criteria,operation='>=',value=r.min} end
    if r.max then desc[#desc+1]={criteria=criteria,operation='<=',value=r.max} end
end
local function inRange(v,r)return not r or (type(v)=='number' and (not r.min or v>=r.min-1e-9) and (not r.max or v<=r.max+1e-9)) end
-- Folder and collection membership come from exact SDK objects; Lightroom's
-- text criteria for them match names, not identities.
local function members(c,a)
    local sets={}
    if a.folder then
        local folder=c:getFolderByPath(a.folder)
        U.check(folder,'FOLDER_NOT_FOUND','No catalog folder at '..a.folder..'; list_folders shows paths')
        sets[#sets+1]=folder:getPhotos(a.include_subfolders==true) or {}
    end
    if a.collection_id then
        local found
        for _,r in ipairs(require('Collections').index(c)) do if r.kind~='set' and tostring(r.object.localIdentifier)==a.collection_id then found=r.object end end
        U.check(found,'COLLECTION_NOT_FOUND','No collection with id '..a.collection_id..'; list_collections shows IDs')
        sets[#sets+1]=found:getPhotos() or {}
    end
    return sets
end
function S.search(a)
    local c,id=C.active(a)
    local query
    if a.query_id then
        query=continuation(a,id,'search')
        for _,k in ipairs(FILTERS) do U.check(a[k]==nil,'INVALID_ARGUMENT','Do not change filters when continuing query_id') end
    else
        local start,finish=dates(a.start_date),dates(a.end_date)
        U.check(not(start and finish) or start<=finish,'INVALID_DATE','start_date must not exceed end_date')
        U.check(a.include_subfolders==nil or a.folder,'INVALID_ARGUMENT','include_subfolders requires folder')
        local desc={combine='intersect'}
        if a.filename then desc[#desc+1]={criteria='filename',operation='any',value=a.filename} end
        if a.rating then desc[#desc+1]={criteria='rating',operation='==',value=a.rating} end
        if a.min_rating then desc[#desc+1]={criteria='rating',operation='>=',value=a.min_rating} end
        for _,k in ipairs(a.keywords or {}) do desc[#desc+1]={criteria='keywords',operation='all',value=k} end
        if start and finish then desc[#desc+1]={criteria='captureTime',operation='in',value=a.start_date,value2=a.end_date}
        elseif start then desc[#desc+1]={criteria='captureTime',operation='>',value=os.date('%Y-%m-%d',start-86400)}
        elseif finish then desc[#desc+1]={criteria='captureTime',operation='<',value=os.date('%Y-%m-%d',finish+86400)} end
        if a.camera then desc[#desc+1]={criteria='camera',operation='all',value=a.camera} end
        if a.lens then desc[#desc+1]={criteria='lens',operation='all',value=a.lens} end
        range(desc,'isoSpeedRating',a.iso);range(desc,'focalLength',a.focal_length)
        if a.flag then desc[#desc+1]={criteria='pick',operation='==',value=FLAGS[a.flag]} end
        if a.color_label then desc[#desc+1]={criteria='labelColor',operation='==',value=LABELS[a.color_label]} end
        if a.edited~=nil then desc[#desc+1]={criteria='hasAdjustments',operation=a.edited and 'isTrue' or 'isFalse'} end
        if a.file_type then desc[#desc+1]={criteria='fileFormat',operation='==',value=FORMATS[a.file_type]} end
        if a.text then desc[#desc+1]={combine='union',{criteria='filename',operation='all',value=a.text},{criteria='title',operation='all',value=a.text},{criteria='caption',operation='all',value=a.text}} end
        -- Values the descriptor cannot express exactly are filtered from one batch read.
        local post={}
        if a.virtual_copy~=nil then post[#post+1]='isVirtualCopy' end
        if a.aperture then range({},'aperture',a.aperture);post[#post+1]='aperture' end
        if a.shutter then range({},'shutter',a.shutter);post[#post+1]='shutterSpeed' end
        local sets=members(c,a)
        local filtered=#desc>0 or #sets>0 or #post>0
        -- SDK catalog queries must not run inside a catalog read-access gate.
        U.check(filtered or a.scope=='catalog' or a.scope=='selection','SCOPE_REQUIRED','Unfiltered search requires scope=selection or scope=catalog')
        U.check(not(a.scope=='selection' and filtered),'INVALID_ARGUMENT','Selection scope cannot be combined with catalog filters')
        if a.scope=='selection' then U.check(c:getTargetPhoto()~=nil,'NO_SELECTION','Select photos explicitly in Lightroom') end
        local photos
        if a.scope=='selection' then photos=c:getTargetPhotos()
        elseif #desc>0 then photos=c:findPhotos({searchDesc=desc})
        elseif #sets>0 then photos=table.remove(sets,1)
        else photos=c:getAllPhotos() end
        for _,set in ipairs(sets) do
            local keep={};for _,p in ipairs(set) do keep[p]=true end
            local out={};for _,p in ipairs(photos) do if keep[p] then out[#out+1]=p end end;photos=out
        end
        if #post>0 and #photos>0 then
            local values=require('BulkMetadata').read(c,photos,post);local out={}
            for _,p in ipairs(photos) do
                local v=values[p] or {}
                if (a.virtual_copy==nil or (v.isVirtualCopy==true)==a.virtual_copy) and inRange(v.aperture,a.aperture) and inRange(v.shutterSpeed,a.shutter) then out[#out+1]=p end
            end
            photos=out
        end
        U.check(#photos<=100000,'QUERY_TOO_LARGE','Narrow filters; query snapshots are limited to 100,000 photos')
        table.sort(photos,function(x,y)return x.localIdentifier<y.localIdentifier end)
        query=remember(id,photos,'search')
    end
    local page,meta=U.page(query.photos,a)
    meta.photos,meta.folder=C.rows(c,page,a.fields,true);meta.query_id=query.id;meta.expires_at=query.time+LIFETIME;return meta
end
function S.selected(a)
    local c,id=C.active(a);local query
    if a.query_id then query=continuation(a,id,'selection')
    else
        local target=c:getTargetPhoto()
        -- Without a target the SDK may return the whole filmstrip. Never expose
        -- that fallback as an ordinary selection, even on later pages.
        query=remember(id,target and c:getTargetPhotos() or {},'selection',target and C.ref(c,target))
    end
    local page,meta=U.page(query.photos,a);meta.photos,meta.folder=C.rows(c,page,a.fields,true)
    meta.target_photo_ref=query.target;meta.query_id=query.id;meta.expires_at=query.time+LIFETIME
    if not query.target then meta.note='No explicit selection' end;return meta
end
return S

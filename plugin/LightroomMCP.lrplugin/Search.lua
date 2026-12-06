local C=require 'Catalog'
local J=require 'JSON'
local U=require 'Util'
local UUID=import 'LrUUID'
local S={}
local queries={}
local function remember(catalogId,photos,kind,target)
    local t=os.time();local count=0
    for k,v in pairs(queries) do if t-v.time>300 or v.catalog_id~=catalogId then queries[k]=nil else count=count+1 end end
    if count>=8 then local old,oldTime;for k,v in pairs(queries) do if not oldTime or v.time<oldTime then old,oldTime=k,v.time end end;queries[old]=nil end
    U.check(#photos<=100000,'QUERY_TOO_LARGE','Narrow scope; query snapshots are limited to 100,000 photos')
    local frozen={};for i,p in ipairs(photos) do frozen[i]=p end
    local qid=UUID.generateUUID();local query={id=qid,catalog_id=catalogId,time=t,photos=frozen,kind=kind,target=target}
    queries[qid]=query;return query
end
local function continuation(a,id,kind)
    local query=queries[a.query_id]
    U.check(query and query.catalog_id==id and os.time()-query.time<=300 and query.kind==kind,'QUERY_EXPIRED','Start a new query; membership expired, belongs to another tool, or catalog changed')
    return query
end
local function dates(s)
    if not s then return end
    local y,m,d=s:match('^(%d%d%d%d)%-(%d%d)%-(%d%d)$');y,m,d=tonumber(y),tonumber(m),tonumber(d)
    U.check(y and y>=1900 and m>=1 and m<=12 and d>=1 and d<=31,'INVALID_DATE','Dates use YYYY-MM-DD, year >= 1900')
    local n=os.time({year=y,month=m,day=d,hour=12});U.check(os.date('%Y-%m-%d',n)==s,'INVALID_DATE','Invalid calendar date');return n
end
function S.search(a)
    local c,id=C.active(a)
    local query
    if a.query_id then
        query=continuation(a,id,'search')
        for _,k in ipairs({'filename','keywords','rating','start_date','end_date','scope'}) do U.check(a[k]==nil,'INVALID_ARGUMENT','Do not change filters when continuing query_id') end
    else
        local start,finish=dates(a.start_date),dates(a.end_date)
        U.check(not(start and finish) or start<=finish,'INVALID_DATE','start_date must not exceed end_date')
        local desc={combine='intersect'}
        if a.filename then desc[#desc+1]={criteria='filename',operation='any',value=a.filename} end
        if a.rating then desc[#desc+1]={criteria='rating',operation='==',value=a.rating} end
        for _,k in ipairs(a.keywords or {}) do desc[#desc+1]={criteria='keywords',operation='all',value=k} end
        if start and finish then desc[#desc+1]={criteria='captureTime',operation='in',value=a.start_date,value2=a.end_date}
        elseif start then desc[#desc+1]={criteria='captureTime',operation='>',value=os.date('%Y-%m-%d',start-86400)}
        elseif finish then desc[#desc+1]={criteria='captureTime',operation='<',value=os.date('%Y-%m-%d',finish+86400)} end
        -- SDK catalog queries must not run inside a catalog read-access gate.
        U.check(#desc>0 or a.scope=='catalog' or a.scope=='selection','SCOPE_REQUIRED','Unfiltered search requires scope=selection or scope=catalog')
        U.check(not(a.scope=='selection' and #desc>0),'INVALID_ARGUMENT','Selection scope cannot be combined with catalog filters')
        if a.scope=='selection' then U.check(c:getTargetPhoto()~=nil,'NO_SELECTION','Select photos explicitly in Lightroom') end
        local photos=a.scope=='selection' and c:getTargetPhotos() or (#desc>0 and c:findPhotos({searchDesc=desc}) or c:getAllPhotos())
        U.check(#photos<=100000,'QUERY_TOO_LARGE','Narrow filters; query snapshots are limited to 100,000 photos')
        table.sort(photos,function(x,y)return x.localIdentifier<y.localIdentifier end)
        query=remember(id,photos,'search')
    end
    local page,meta=U.page(query.photos,a)
    meta.photos=C.summaries(c,page);meta.query_id=query.id;meta.expires_at=query.time+300;return meta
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
    local page,meta=U.page(query.photos,a);meta.photos=C.summaries(c,page);meta.has_target_photo=query.target~=nil
    meta.target_photo_ref=query.target or J.null;meta.query_id=query.id;meta.expires_at=query.time+300
    meta.note=query.target and 'Explicit selection captured at query creation' or 'No explicit selection';return meta
end
return S

local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local L={}
local function children(parent)
    local rows={}
    for _,c in ipairs(parent:getChildCollections()) do rows[#rows+1]={object=c,name=c:getName(),kind=c:isSmartCollection() and 'smart' or 'collection'} end
    for _,s in ipairs(parent:getChildCollectionSets()) do rows[#rows+1]={object=s,name=s:getName(),kind='set'} end
    table.sort(rows,function(a,b)return a.name<b.name end);return rows
end
function L.index(c)
    local out={}
    local function walk(p,prefix,depth)
        U.check(depth<=64,'TREE_TOO_DEEP','Collection tree exceeds depth limit')
        for _,r in ipairs(children(p)) do
            r.path=prefix..r.name;out[#out+1]=r
            if r.kind=='set' then walk(r.object,r.path..'/',depth+1) end
        end
    end
    walk(c,'',0);return out
end
function L.resolve(c,name,includeSets)
    local matches={}
    for _,r in ipairs(L.index(c)) do if (r.path==name or (not name:find('/',1,true) and r.name==name)) and (includeSets or r.kind~='set') then matches[#matches+1]=r end end
    U.check(#matches>0,'COLLECTION_NOT_FOUND','No collection named '..name)
    U.check(#matches==1,'AMBIGUOUS_COLLECTION','Use a full Parent/Collection path');return matches[1]
end
function L.list(a)
    local c=C.active(a);local rows=J.array()
    for _,r in ipairs(L.index(c)) do rows[#rows+1]={name=r.name,path=r.path,kind=r.kind} end
    local page,meta=U.page(rows,a);meta.collections=page;return meta
end
function L.create(a)
    local c=C.active(a);U.leaf(a.name);local parent
    if a.parent then U.check(not a.parent:match('^/') and not a.parent:match('/$') and not a.parent:find('//',1,true),'INVALID_PATH','Invalid collection set path') end
    for segment in (a.parent or ''):gmatch('[^/]+') do
        U.leaf(segment);local found
        for _,r in ipairs(children(parent or c)) do
            if r.name==segment then U.check(r.kind=='set' and not found,'COLLECTION_COLLISION','Parent path is ambiguous or is not a set');found=r.object end
        end
        if not found then C.write(c,'Create collection set',function()found=c:createCollectionSet(segment,parent,true)end) end
        U.check(found,'COLLECTION_CREATE_FAILED','Lightroom did not create parent set');parent=found
    end
    for _,r in ipairs(children(parent or c)) do U.check(r.name~=a.name,'COLLECTION_EXISTS','Collection/set name already exists at destination') end
    C.write(c,'Create collection',function()
        U.check(c:createCollection(a.name,parent,false),'COLLECTION_CREATE_FAILED','Lightroom did not create collection')
    end)
    return {path=(a.parent and a.parent..'/' or '')..a.name,created=true}
end
function L.modify(a,remove)
    local c=C.active(a);local row=L.resolve(c,a.collection_name);local photos=C.many(c,a.photo_ids)
    U.check(row.kind=='collection','SMART_COLLECTION','Smart collection membership is rule-based')
    C.write(c,remove and 'Remove photos from collection' or 'Add photos to collection',function()
        if remove then row.object:removePhotos(photos) else row.object:addPhotos(photos) end
    end)
    return {collection=row.path,photo_refs=U.clone(a.photo_ids),updated=#photos}
end
function L.photos(a)
    local c=C.active(a);local row=L.resolve(c,a.collection_name);local photos=row.object:getPhotos()
    table.sort(photos,function(x,y)return x.localIdentifier<y.localIdentifier end)
    local page,meta=U.page(photos,a);meta.photos=C.summaries(c,page);meta.collection=row.path;return meta
end
function L.delete(a)
    local c=C.active(a);local r=L.resolve(c,a.collection_name,true)
    C.write(c,'Delete collection',function()
        U.check(r.kind~='set' or #children(r.object)==0,'COLLECTION_SET_NOT_EMPTY','Remove child collections explicitly before deleting this set')
        r.object:delete()
    end);return {deleted=r.path,photos_deleted=false}
end
return L

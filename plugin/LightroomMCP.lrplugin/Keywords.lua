local C=require 'Catalog'
local U=require 'Util'
local J=require 'JSON'
local K={}
local String=import 'LrStringUtils'
local function fold(s) return String.lower(s) end
function K.path(k)
    local parts={};local count=0
    while k do count=count+1;U.check(count<=64,'TREE_TOO_DEEP','Keyword hierarchy too deep');table.insert(parts,1,k:getName());k=k:getParent() end
    return table.concat(parts,'|')
end
function K.index(c)
    local out={byPath={},byName={}}
    local function walk(parent,prefix,depth)
        U.check(depth<=64,'TREE_TOO_DEEP','Keyword hierarchy too deep');local rows={}
        for _,kw in ipairs(parent and parent:getChildren() or c:getKeywords()) do
            local attr=kw:getAttributes() or {};rows[#rows+1]={object=kw,name=kw:getName(),attributes=attr}
        end
        table.sort(rows,function(a,b)return a.name<b.name end)
        for _,r in ipairs(rows) do
            r.path=prefix..r.name;r.foldedPath=fold(r.path);r.foldedName=fold(r.name);out[#out+1]=r
            for _,entry in ipairs({{out.byPath,r.foldedPath},{out.byName,r.foldedName}}) do
                local map,key=entry[1],entry[2];map[key]=map[key] or {};map[key][#map[key]+1]=r
            end
            walk(r.object,r.path..'|',depth+1)
        end
    end
    walk(nil,'',0);return out
end
function K.resolve(c,name,optional,index)
    index=index or K.index(c)
    local rows=(name:find('|',1,true) and index.byPath or index.byName)[fold(name)] or {}
    U.check(#rows<=1,'AMBIGUOUS_KEYWORD','Use a full Parent|Child keyword path')
    if not optional then U.check(#rows>0,'KEYWORD_NOT_FOUND','No keyword '..name) end;return rows[1]
end
local function parts(path)
    U.check(path~='' and not path:match('^|') and not path:match('|$') and not path:find('||',1,true),'INVALID_KEYWORD','Invalid keyword path')
    local out={};for name in path:gmatch('[^|]+') do U.check(name:match('%S') and not name:find('[\r\n%z]'),'INVALID_KEYWORD','Invalid keyword name');out[#out+1]=name end;U.check(#out<=64,'TREE_TOO_DEEP','Keyword hierarchy too deep');return out
end
function K.matches(row,query)
    query=fold(query)
    if row.foldedPath:find(query,1,true) then return true end
    for _,synonym in ipairs(row.attributes.synonyms or {}) do if fold(synonym):find(query,1,true) then return true end end
    return false
end
function K.list(a)
    local c=C.active(a);local index=K.index(c);local parent=a.parent and K.resolve(c,a.parent,false,index) or nil;local rows=J.array()
    for _,r in ipairs(index) do
        if (not parent or r.path:sub(1,#parent.path+1)==parent.path..'|') and (not a.query or K.matches(r,a.query)) then
            rows[#rows+1]=a.paths_only and r.path or {name=r.name,path=r.path,synonyms=J.array(U.clone(r.attributes.synonyms or {})),attributes=U.clone(r.attributes)}
        end
    end
    local page,meta=U.page(rows,a);meta.keywords=page;return meta
end
function K.set(a)
    local c=C.active(a);local photos=C.many(c,a.photo_ids);local adds,removes={},{};local index=K.index(c)
    U.check(#(a.add_keywords or {})+#(a.remove_keywords or {})>0,'INVALID_ARGUMENT','Provide keywords to add or remove')
    for _,name in ipairs(a.add_keywords or {}) do
        local p=parts(name);local r=K.resolve(c,name,true,index)
        U.check(r or a.create_missing~=false,'KEYWORD_NOT_FOUND','Keyword missing and create_missing=false')
        adds[#adds+1]={row=r,parts=p}
    end
    local removedPaths=J.array();local seenRemove={}
    for _,name in ipairs(a.remove_keywords or {}) do
        parts(name);local exact=name:find('|',1,true)~=nil
        for _,row in ipairs((exact and index.byPath or index.byName)[fold(name)] or {}) do
            if not seenRemove[row.object] then
                seenRemove[row.object]=true;removes[#removes+1]=row.object;removedPaths[#removedPaths+1]=row.path
            end
        end
    end
    -- Reject conflicts before creating any new keyword levels.
    for _,add in ipairs(adds) do
        U.check(not add.row or not seenRemove[add.row.object],'KEYWORD_CONFLICT','Cannot add and remove the same keyword')
        local full=table.concat(add.parts,'|')
        for _,name in ipairs(a.remove_keywords or {}) do
            U.check(fold(name)~=fold(name:find('|',1,true) and full or add.parts[#add.parts]),'KEYWORD_CONFLICT','Cannot add and remove the same keyword')
        end
    end
    -- Plan all shared parents before creation; preserve collisions as ambiguity.
    local paths,levels={},{}
    for _,row in ipairs(index) do
        local key=row.foldedPath
        if paths[key] then paths[key].ambiguous=true else paths[key]={object=row.object} end
    end
    for _,add in ipairs(adds) do
        if add.row then add.node={object=add.row.object}
        else
            local parent,path=nil,''
            for depth,name in ipairs(add.parts) do
                path=path=='' and name or path..'|'..name;local key=fold(path);local node=paths[key]
                U.check(not node or not node.ambiguous,'AMBIGUOUS_KEYWORD','Sibling names collide')
                if not node then
                    node={name=name,parent=parent};paths[key]=node
                    levels[depth]=levels[depth] or {};levels[depth][#levels[depth]+1]=node
                end
                parent=node
            end
            add.node=parent
        end
    end
    -- Each depth commits before child creation can use its new parent object.
    for depth=1,64 do
        local level=levels[depth]
        if level then C.write(c,'Create keyword level',function()
            for _,node in ipairs(level) do
                node.object=c:createKeyword(node.name,{},true,node.parent and node.parent.object,true)
                U.check(node.object,'KEYWORD_CREATE_FAILED','Lightroom did not create keyword')
            end
        end) end
    end
    for _,add in ipairs(adds) do add.object=add.node.object end
    local existing,errors=require('BulkMetadata').read(c,photos,{'keywords'})
    local changes={}
    for _,p in ipairs(photos) do
        U.check(not errors[p].keywords,'METADATA_UNAVAILABLE','Cannot read existing keyword assignments')
        local present={};for _,kw in ipairs(existing[p].keywords or {}) do present[kw]=true end
        local change={photo=p,add={},remove={}}
        for _,kw in ipairs(removes) do if present[kw] then change.remove[#change.remove+1]=kw end end
        for _,add in ipairs(adds) do if not present[add.object] then change.add[#change.add+1]=add.object;present[add.object]=true end end
        if #change.add+#change.remove>0 then changes[#changes+1]=change end
    end
    for first=1,#changes,100 do C.write(c,'Change photo keywords',function()
        for i=first,math.min(#changes,first+99) do local change=changes[i]
            for _,kw in ipairs(change.remove) do change.photo:removeKeyword(kw) end
            for _,kw in ipairs(change.add) do change.photo:addKeyword(kw) end
        end
    end) end
    local refs=J.array();local addedPaths=J.array()
    for _,p in ipairs(photos) do refs[#refs+1]=C.ref(c,p) end
    for _,add in ipairs(adds) do addedPaths[#addedPaths+1]=K.path(add.object) end
    table.sort(removedPaths);table.sort(addedPaths)
    return {updated=#photos,changed=#changes,unchanged=#photos-#changes,photo_refs=refs,added_keyword_paths=addedPaths,removed_keyword_paths=removedPaths,catalog_keywords_deleted=false}
end
function K.rename(a)
    local c=C.active(a);local r=K.resolve(c,a.keyword);U.check(#parts(a.new_name)==1,'INVALID_KEYWORD','A name cannot contain |')
    local parent=r.object:getParent();local names={}
    for _,k in ipairs(parent and parent:getChildren() or c:getKeywords()) do
        local name=k:getName();names[fold(name)]=true
        U.check(k==r.object or fold(name)~=fold(a.new_name),'KEYWORD_COLLISION','Sibling name already exists')
    end
    local function rename(name)
        C.write(c,'Rename keyword',function()
            U.check(r.object:setAttributes({keywordName=name,ignoreCase=true}),'RENAME_FAILED','Lightroom refused the keyword rename')
        end)
        U.check(r.object:getName()==name,'RENAME_NOT_APPLIED','Lightroom did not apply the requested name; inspect the keyword')
    end
    if r.name~=a.new_name then
        if fold(r.name)==fold(a.new_name) then
            local temporary='Lightroom MCP rename '..(import 'LrUUID').generateUUID()
            U.check(not names[fold(temporary)],'KEYWORD_COLLISION','Temporary sibling name exists')
            rename(temporary)
            local ok,err=(import 'LrTasks').pcall(rename,a.new_name)
            if not ok then
                local restored=(import 'LrTasks').pcall(rename,r.name)
                U.fail('RENAME_NOT_APPLIED',tostring(err)..(restored and '; original name restored' or '; inspect temporary keyword '..temporary))
            end
        else rename(a.new_name) end
    end
    return {previous_path=r.path,path=K.path(r.object)}
end
return K

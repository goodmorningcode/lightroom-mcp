local J=require 'JSON'
local U=require 'Util'
local V=require 'Validate'
local C=require 'Catalog'
local S=require 'Search'
local L=require 'Collections'
local K=require 'Keywords'
local M=require 'Metadata'
local D=require 'Develop'
local Masks=require 'Masks'
local Cleanup=require 'Cleanup'
local IO=require 'IO'
local Paths=require 'Paths'
local Path=import 'LrPathUtils'
local X={}
local contracts=J.decode(U.read(Path.child(_PLUGIN.path,'tools.json')))
local definitions={};for _,t in ipairs(contracts) do definitions[t.name]=t end
local schemas={};for _,t in ipairs(contracts) do if t.backend=='lightroom' then schemas[t.name]=t.validation end end
local handlers={
    lightroom_status=C.status,resolve_photo=C.lookup,search_photos=S.search,get_selected_photos=S.selected,
    get_photo_metadata=M.get,get_photo_preview=IO.preview,set_gps=M.gps,
    set_location=function(a)return M.patch(a,'location')end,set_metadata=function(a)return M.patch(a,'metadata')end,
    list_collections=L.list,create_collection=L.create,add_to_collection=function(a)return L.modify(a,false)end,
    remove_from_collection=function(a)return L.modify(a,true)end,get_collection_photos=L.photos,delete_collection=L.delete,
    set_keywords=K.set,list_keywords=K.list,rename_keyword=K.rename,set_rating=M.rating,set_flag=M.flag,
    export_photo_metadata=IO.metadata,set_color_label=M.colorLabel,
    list_develop_presets=D.list,get_develop_preset=D.preset,compare_develop_presets=D.compare,
    create_develop_preset=D.create,export_develop_preset=D.export,apply_develop_preset=D.apply,
    copy_develop_settings=D.copy,set_develop_settings=D.set,get_develop_settings=D.get,create_snapshot=D.snapshot,
    list_snapshots=D.snapshots,apply_snapshot=D.applySnapshot,delete_snapshot=D.deleteSnapshot,apply_auto_adjustments=D.auto,
    list_masks=Masks.list,get_mask_settings=Masks.get,create_mask=Masks.create,
    set_mask_geometry=Masks.geometry,set_mask_settings=Masks.set,delete_mask=Masks.delete,invert_mask=Masks.invert,
    open_cleanup_tool=Cleanup.open,list_cleanup_spots=Cleanup.list,get_cleanup_spot=Cleanup.get,
    edit_cleanup_spot=Cleanup.edit,delete_cleanup_spot=Cleanup.delete,
    list_folders=L.folders,set_lens_blur=require('Enhance').lensBlur,apply_denoise=require('Enhance').denoise,create_virtual_copy=require('VirtualCopies').create,
}
-- Internal renderer is never included in MCP discovery or accepted via the public Rust tool router.
for _,t in ipairs(contracts) do if t.name=='export_photos' then
    local schema=U.clone(t.validation)
    schema.properties.photo_id=schema.properties.photo_ids.items;schema.properties.photo_ids=nil
    schema.properties.expected_settings={type='object',additionalProperties=true}
    schema.required=J.array({'catalog_id','photo_id','destination'})
    schemas._render_photo=schema;handlers._render_photo=IO.render
end end
-- Only Rust creates this validated recursive manifest. It is not an MCP tool.
schemas._import_photos={type='object',additionalProperties=false,required={'catalog_id','files','recursive'},properties={
    catalog_id={type='string',minLength=1,maxLength=4096},recursive={type='boolean'},collection_name={type='string',minLength=1,maxLength=4096},
    files={type='array',minItems=1,maxItems=1000,items={type='object',additionalProperties=false,required={'source','target'},properties={
        source={type='string',minLength=1,maxLength=4096},target={type='string',minLength=1,maxLength=4096}}}},
}}
handlers._import_photos=IO.import
local Decisions=require 'Decisions'
for _,t in ipairs(contracts) do if t.name=='apply_photo_decisions' then
    schemas._plan_decisions={type='object',additionalProperties=false,required={'catalog_id','decisions'},properties={catalog_id=t.validation.properties.catalog_id,decisions=t.validation.properties.decisions,allow_partial={type='boolean'}}}
end end
schemas._apply_decisions={type='object',additionalProperties=false,required={'catalog_id','items','allow_partial'},properties={catalog_id={type='string',minLength=1,maxLength=4096},allow_partial={type='boolean'},items={type='array',minItems=1,maxItems=1000,items={type='object'}}}}
handlers._plan_decisions=Decisions.plan;handlers._apply_decisions=Decisions.apply
schemas._sheet_members={type='object',additionalProperties=false,required={'catalog_id'},properties={catalog_id={type='string'},photo_refs={type='array',minItems=1,maxItems=10000,items={type='string'}},use_selection={type='boolean'}}}
schemas._sheet_thumbnails={type='object',additionalProperties=false,required={'catalog_id','sheet_id','request_id','photo_refs'},properties={catalog_id={type='string'},sheet_id={type='string'},request_id={type='string'},preview_mode={type='string',enum=J.array({'auto','fast','fresh'})},facts={type='boolean'},photo_refs={type='array',minItems=1,maxItems=36,items={type='string'}}}}
handlers._sheet_members=IO.sheetMembers;handlers._sheet_thumbnails=IO.sheetThumbnails
schemas._preview_cache_info={type='object',additionalProperties=false,required={'catalog_id','photo_refs'},properties={catalog_id={type='string'},photo_refs={type='array',maxItems=36,items={type='string'}}}}
handlers._preview_cache_info=IO.cacheInfo
schemas._comparison_preview={type='object',additionalProperties=false,required={'catalog_id','photo_id','size'},properties={catalog_id={type='string'},photo_id={type='string'},size={type='integer',minimum=256,maximum=1600},mode={type='string',enum=J.array({'auto','fast','fresh'})}}}
handlers._comparison_preview=IO.comparisonPreview
-- Diagnostic for `lightroom-mcp bench-previews` only; read-only, never in tools.json.
schemas._benchmark_previews={type='object',additionalProperties=false,required={'catalog_id'},properties={catalog_id={type='string'},limit={type='integer',minimum=1,maximum=50},
    edges={type='array',minItems=1,maxItems=8,items={type='integer',minimum=64,maximum=4096}}}}
handlers._benchmark_previews=require('Benchmark').previews
-- `bench-previews --after-edit` only: nudges Exposure2012 by 0.01 and restores it.
schemas._benchmark_after_edit={type='object',additionalProperties=false,required={'catalog_id','phase'},properties={catalog_id={type='string'},
    phase={type='string',enum=J.array({'info','A','B'})},wait_seconds={type='integer',minimum=1,maximum=30}}}
handlers._benchmark_after_edit=require('Benchmark').afterEdit
-- Only these writes are independent of catalog-wide collections/keywords/presets.
local photoOnly={set_develop_settings=true,copy_develop_settings=true,apply_develop_preset=true,
    create_snapshot=true,apply_snapshot=true,delete_snapshot=true,apply_auto_adjustments=true,set_rating=true,set_flag=true,set_color_label=true,set_metadata=true,set_gps=true,set_location=true,_render_photo=true,_apply_decisions=true}
handlers.apply_look=require('Looks').apply;photoOnly.apply_look=true
local developUI={list_masks=true,get_mask_settings=true,create_mask=true,set_mask_geometry=true,set_mask_settings=true,delete_mask=true,invert_mask=true,set_lens_blur=true,apply_denoise=true,
    open_cleanup_tool=true,list_cleanup_spots=true,get_cleanup_spot=true,edit_cleanup_spot=true,delete_cleanup_spot=true}
-- Resolve aliases to immutable catalog identities before scheduling. Two clients
-- using a filename and numeric ID for the same photo must share the same lock.
function X.prepare(name,args)
    U.check(handlers[name] and schemas[name],'UNKNOWN_TOOL','Action is not allowed')
    V.schema(schemas[name],args)
    local resources={keys={},write=(definitions[name] or {}).write or name=='_render_photo' or name=='_import_photos' or name=='_apply_decisions' or name=='_benchmark_after_edit',bypass=name=='lightroom_status'}
    if resources.bypass then return args,resources end
    args=U.clone(args)
    local c=args.catalog_id and C.active(args)
    local resolvePhoto=c and C.batchResolver(c)
    local function resolve(selector)
        local ref=C.ref(c,resolvePhoto(selector));resources.keys[ref]=true;return ref
    end
    -- Lookup must return every candidate (or none), not require one exact match.
    if c and name~='resolve_photo' then
        for _,key in ipairs({'photo_id','source_id'}) do if args[key] then args[key]=resolve(args[key]) end end
        if args.edits then
            -- Group items expand to one entry per photo; resolved references replace the
            -- selectors in place (exposure_offsets keys follow their photo).
            local flat=D.expand(args.edits);local selectors=J.array()
            for _,e in ipairs(flat) do selectors[#selectors+1]=e.selector end
            local batch=C.resolveMany(c,selectors,{allow_partial=args.allow_partial,resolve=resolvePhoto})
            for i,item in ipairs(batch.items) do
                D.unique(item)
                if item.photo_ref then resources.keys[item.photo_ref]=true;D.rename(flat[i],item.photo_ref) end
            end
            D.rekey(flat)
        end
        for _,key in ipairs({'photo_ids','target_ids'}) do
            if args[key] and args.allow_partial then
                local batch=C.resolveMany(c,args[key],{allow_partial=true,resolve=resolvePhoto})
                for _,item in ipairs(batch.items) do if item.photo_ref then resources.keys[item.photo_ref]=true end end
            elseif args[key] then
                local unique,seen=J.array(),{}
                for _,value in ipairs(args[key]) do local ref=resolve(value);if not seen[ref] then seen[ref]=true;unique[#unique+1]=ref end end
                args[key]=unique
            end
        end
    end
    -- Catalog-wide changes (imports, collection/keyword creation, preset changes)
    -- cannot safely be treated as independent edits merely because they name photos.
    if name=='_sheet_thumbnails' then for _,ref in ipairs(args.photo_refs) do resources.keys[ref]=true end end
    if name=='_apply_decisions' then for _,row in ipairs(args.items) do resources.keys[row.photo_ref]=true end end
    resources.global=resources.write and not photoOnly[name] or (not resources.write and next(resources.keys)==nil)
    -- Even controller reads select a photo/mask. Serialize these with each other,
    -- but let unrelated background photo operations continue.
    if developUI[name] then resources.ui=true;resources.write=true;resources.global=false end
    for _,key in ipairs({'destination','destination_dir'}) do
        if args[key] then resources.keys['file:'..Paths.key(args[key])]=true end
    end
    return args,resources
end
function X.run(name,args,ctx)
    U.check(handlers[name] and schemas[name],'UNKNOWN_TOOL','Action is not allowed')
    V.schema(schemas[name],args)
    if args.catalog_id then C.active(args) end
    -- Defense in depth for filesystem arguments: Rust canonicalizes against configured
    -- roots; Lua rejects control characters, relative paths and traversal in the mailbox.
    for _,k in ipairs({'source_path','copy_to','destination','destination_dir'}) do
        local s=args[k]
        if s then Paths.validate(s) end
    end
    if ctx then ctx.check_cancel() end
    local result=handlers[name](args,ctx)
    -- Internal actions feed Rust unchanged; public results omit empty values.
    if name:sub(1,1)~='_' then U.prune(result) end
    return result
end
function X.names()local out=J.array();for name in pairs(handlers) do out[#out+1]=name end;table.sort(out);return out end
return X

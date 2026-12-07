#!/usr/bin/env python3
"""Single source for public contracts. Runtime has no Python dependency."""
import json
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
def string(minimum=1,maximum=4096,**kw): return dict(type='string',minLength=minimum,maxLength=maximum,**kw)
def number(lo,hi,integer=False): return dict(type='integer' if integer else 'number',minimum=lo,maximum=hi)
def array(item,lo=1,hi=1000,unique=True): return dict(type='array',items=item,minItems=lo,maxItems=hi,uniqueItems=unique)
def obj(props,required=(),**kw): return dict(type='object',properties=props,required=list(required),additionalProperties=False,**kw)
def enum(*v): return dict(type='string',enum=list(v))
B={'type':'boolean'}; S=string(); TEXT=string(0,16384)
# Photo references and catalog_id are explained once in src/mcp_instructions.txt.
REF=string(); REFS=array(REF); CAT=string()
PAGE={'limit':number(0,500,True),'offset':number(0,10000000,True)}
# Rows default to photo_ref, filename and non-default rating/flag/label/virtual-copy/edited facts.
FIELDS={'fields':array(enum('path','dimensions','format','title','copy_name'),hi=5)}
DETAIL={'detail':B}
D={}
# Lightroom default per key; compact reads report only keys whose value differs. Keys without a neutral value are always reported.
NEUTRAL={}
def add(keys,typ,neutral=0):
 for key in keys.split():
  D[key]=typ.copy()
  if neutral is not None: NEUTRAL[key]=neutral
add('WhiteBalance',string(1,128),'As Shot'); add('ToneCurveName2012',string(1,128),'Linear')
add('ConvertToGrayscale',B,False)
add('Temperature',number(1000,50000),None); add('Tint',number(-150,150),None); add('Exposure2012',number(-5,5))
add('Contrast2012 Highlights2012 Shadows2012 Whites2012 Blacks2012 Texture Clarity2012 Dehaze Vibrance Saturation ParametricShadows ParametricDarks ParametricLights ParametricHighlights LensManualDistortionAmount PerspectiveVertical PerspectiveHorizontal PerspectiveAspect PostCropVignetteAmount PostCropVignetteRoundness',number(-100,100))
for group in ['Hue','Saturation','Luminance']:
 for color in ['Red','Orange','Yellow','Green','Aqua','Blue','Purple','Magenta']:
  add(group+'Adjustment'+color,number(-100,100))
add('ParametricShadowSplit ParametricMidtoneSplit ParametricHighlightSplit SharpenDetail SharpenEdgeMasking LuminanceSmoothing LuminanceNoiseReductionDetail LuminanceNoiseReductionContrast ColorNoiseReduction ColorNoiseReductionDetail ColorNoiseReductionSmoothness PostCropVignetteMidpoint PostCropVignetteFeather GrainAmount GrainSize GrainFrequency',number(0,100))
add('Sharpness',number(0,150),40); add('SharpenRadius',number(.5,3),1); add('LensProfileEnable',number(0,1,True)); add('PerspectiveRotate',number(-10,10)); add('PerspectiveScale',number(50,150),100); add('PerspectiveUpright',number(0,6,True)); add('PostCropVignetteStyle',number(1,3,True),1); add('CropTop CropLeft',number(0,1)); add('CropBottom CropRight',number(0,1),1); add('CropAngle',number(-45,45))
# Lightroom's non-zero defaults for detail, tone-curve splits and effects.
NEUTRAL.update(SharpenDetail=25,ColorNoiseReduction=25,ColorNoiseReductionDetail=50,ColorNoiseReductionSmoothness=50,LuminanceNoiseReductionDetail=50,ParametricShadowSplit=25,ParametricMidtoneSplit=50,ParametricHighlightSplit=75,GrainSize=25,GrainFrequency=50,PostCropVignetteMidpoint=50,PostCropVignetteFeather=50,VignetteMidpoint=50)
# Color Grading wheels (shadow/highlight hue and saturation keep their legacy SplitToning names), B&W mix,
# Calibration and lens-correction controls, as listed by photo:getDevelopSettings() in Lightroom Classic 15.
add('ColorGradeGlobalHue ColorGradeMidtoneHue SplitToningShadowHue SplitToningHighlightHue',number(0,360))
add('ColorGradeBlending ColorGradeGlobalSat ColorGradeMidtoneSat SplitToningShadowSaturation SplitToningHighlightSaturation VignetteMidpoint PostCropVignetteHighlightContrast',number(0,100))
NEUTRAL.update(ColorGradeBlending=50,VignetteMidpoint=50)
add('ColorGradeGlobalLum ColorGradeMidtoneLum ColorGradeShadowLum ColorGradeHighlightLum SplitToningBalance ShadowTint RedHue RedSaturation GreenHue GreenSaturation BlueHue BlueSaturation VignetteAmount PerspectiveX PerspectiveY',number(-100,100))
for color in ['Red','Orange','Yellow','Green','Aqua','Blue','Purple','Magenta']:
 add('GrayMixer'+color,number(-100,100))
# Defringe hue bounds: references disagree, so these are the intersection of the published ranges.
add('DefringePurpleAmount DefringeGreenAmount',number(0,20)); add('DefringePurpleHueLo',number(30,60),30); add('DefringePurpleHueHi',number(40,100),70); add('DefringeGreenHueLo',number(0,50),40); add('DefringeGreenHueHi',number(50,100),60)
add('AutoLateralCA',number(0,1,True)); add('LensProfileDistortionScale LensProfileVignettingScale',number(0,200),100)
for key in ['ToneCurvePV2012','ToneCurvePV2012Red','ToneCurvePV2012Green','ToneCurvePV2012Blue']:
 add(key,array(number(0,255,True),4,64,False),[0,0,255,255])
D['Temperature']={'anyOf':[number(-100,100),number(1000,50000)],'description':'Relative white balance (-100..100) for rendered formats, or Kelvin (1000..50000) for RAW; adapter checks the current representation.'}
D=dict(sorted(D.items()))
assert set(NEUTRAL)<=set(D)
# Develop settings are checked in code (Validate.lua, contracts.rs) against develop.json so that
# relative writes and clear messages are possible; the schema only says "object".
SETTINGS=dict(type='object',minProperties=1)
KEYS=array(dict(type='string',enum=list(D)),1,len(D))
COLORS=['Red','Orange','Yellow','Green','Aqua','Blue','Purple','Magenta']
def fmt(v): return str(int(v)) if float(v).is_integer() else str(v)
def span(t):
 lo,hi=t['minimum'],t['maximum']
 if t['type']=='integer' and (lo,hi)==(0,1): return '0|1'
 text=f'±{fmt(hi)}' if lo==-hi else f'{fmt(lo)}..{fmt(hi)}'
 return text+(' int' if t['type']=='integer' else '')
def dense():
 groups={}
 for k,t in D.items():
  if t.get('type') in ('number','integer'): groups.setdefault(span(t),[]).append(k)
 parts=[]
 for r,keys in groups.items():
  keys=list(keys);out=[]
  for k in list(keys):
   for c in COLORS:
    if k.endswith(c) and all(k[:-len(c)]+x in keys for x in COLORS):
     stem=k[:-len(c)]
     if stem+'<C>' not in out: out.append(stem+'<C>')
     break
   else: out.append(k)
  parts.append(r+': '+' '.join(out))
 return ('Develop keys and ranges. '+'; '.join(parts)+'; Temperature: Kelvin 1000..50000 on raw, ±100 on rendered files.'
  ' <C> = '+' '.join(COLORS)+'. WhiteBalance text (As Shot, Auto, Custom); ToneCurveName2012 text; ConvertToGrayscale bool;'
  ' ToneCurvePV2012, ToneCurvePV2012Red/Green/Blue: flat x,y list 0..255, 2-32 points, x rising from 0 to 255.'
  ' ColorGrade*/SplitToning* = Color Grading (shadow/highlight wheels use SplitToning names); ShadowTint, Red/Green/BlueHue/Saturation = Calibration; GrayMixer<C> = B&W mix, only with ConvertToGrayscale true.')
SELECT={'preset_name':S,'preset_uuid':S,'preset_folder':S,'preset_scope':enum('lightroom','plugin')}
CHOICE=[{'required':['preset_name']},{'required':['preset_uuid']}]
SELECTOR=obj(SELECT,anyOf=CHOICE)
SAFE={'snapshot':B,'expected_settings':dict(type='object',additionalProperties=True)}
EXPORT={'format':enum('jpeg','png','tiff','original'),'quality':number(0,100,True),'width':number(1,65535,True),'height':number(1,65535,True),'on_existing':enum('rename','overwrite','skip'),'strip_gps':B,'color_space':enum('sRGB','AdobeRGB','ProPhotoRGB'),'tiff_bit_depth':dict(type='integer',enum=[8,16])}
def one_of(*keys):
 """Exactly one of keys (validation only; tool descriptions state the rule)."""
 return [{'required':[k],'not':{'anyOf':[{'required':[o]} for o in keys if o!=k]}} for k in keys]
WIRE_DROP={'minLength','maxLength','uniqueItems','not'}
def wire(s,top=True):
 """Definition sent to clients: validation-only keywords removed. Runtime validation uses the full schema."""
 if 'wire' in s: return s['wire']
 out={}
 for k,v in s.items():
  if k in WIRE_DROP or (k=='additionalProperties' and not top) or (k=='required' and not v) or (k=='minItems' and v==1): continue
  if k=='anyOf' and not any('type' in b for b in v): continue
  if k=='properties': v={n:wire(x,False) for n,x in v.items()}
  elif k=='items': v=wire(v,False)
  elif k=='anyOf': v=[wire(b,False) for b in v]
  out[k]=v
 return out
def strip(s):
 """Validation schema: the wire overrides removed."""
 if isinstance(s,dict): return {k:strip(v) for k,v in s.items() if k!='wire'}
 if isinstance(s,list): return [strip(v) for v in s]
 return s
T=[]
def tool(name,description,props=None,required=(),write=False,backend='lightroom',catalog=True,**schema):
 p=dict(props or {}); req=list(required)
 if catalog: p={'catalog_id':CAT,**p}; req=['catalog_id',*req]
 full=obj(p,req,**schema)
 T.append(dict(name=name,description=description,backend=backend,write=write,inputSchema=wire(full),validation=strip(full),annotations={'readOnlyHint':not write,'destructiveHint':write}))
tool('lightroom_status','Active catalog (catalog_id), plugin version and capabilities.',catalog=False)
RANGE=dict(type='object',properties={'min':{'type':'number'},'max':{'type':'number'}},additionalProperties=False,minProperties=1)
tool('search_photos','Search the catalog; filters combine (AND). Returns query_id for paging (60 minutes). shutter is in seconds; folder from list_folders; collection_id from list_collections; text matches filename, title or caption.',{**FIELDS,'filename':S,'keywords':array(S),'rating':number(0,5,True),'min_rating':number(0,5,True),'start_date':string(10,10),'end_date':string(10,10),'camera':S,'lens':S,'iso':RANGE,'focal_length':RANGE,'aperture':RANGE,'shutter':RANGE,'flag':enum('pick','reject','none'),'color_label':enum('red','yellow','green','blue','purple','none'),'edited':B,'file_type':enum('raw','dng','jpeg','tiff','heic','psd','video'),'virtual_copy':B,'folder':S,'include_subfolders':B,'collection_id':S,'text':S,'query_id':S,'scope':enum('selection','catalog'),**PAGE})
tool('get_selected_photos','Explicit selection only (none selected: empty). Returns target_photo_ref and a query_id that freezes membership for paging (60 minutes).',{**PAGE,**FIELDS,'query_id':S})
tool('get_photo_metadata','EXIF, IPTC, GPS, keywords, virtual-copy identity and a Develop summary.',{'photo_id':REF,'profile':enum('labels','summary','full'),'include_develop':B,**FIELDS},['photo_id'])
tool('get_photo_preview','JPEG of a photo from Lightroom previews or SDK thumbnails (up to 10 s wait, no export render); always freshness=unverified. size is the requested long edge, default 512. A missing image is reported as not ready: never repeat edits to get one.',{'photo_id':REF,'size':number(64,2048,True),'mode':enum('auto','fast','fresh'),**DETAIL},['photo_id'])
tool('set_gps','Set GPS coordinates; altitude is kept unless given or cleared.',{'photo_ids':REFS,'latitude':number(-90,90),'longitude':number(-180,180),'altitude':number(-20000,100000),'clear_altitude':B},['photo_ids','latitude','longitude'],True)
tool('set_location','Change only the given IPTC location fields; empty text clears one.',{'photo_ids':REFS,**{k:TEXT for k in ['sublocation','city','state_province','country','iso_country_code']}},['photo_ids'],True)
IPTC_FIELDS=['title','caption','headline','creator','creator_job_title','creator_address','creator_city','creator_state_province','creator_postal_code','creator_country','creator_phone','creator_email','creator_url','copyright','rights_usage_terms','copyright_info_url','iptc_subject_code','description_writer','iptc_category','iptc_other_categories','date_created','intellectual_genre','scene','job_identifier','instructions','provider','source']
tool('set_metadata','Change the given IPTC fields; empty text clears one. EXIF and copyright status are read-only.',{'photo_ids':REFS,**{k:TEXT for k in IPTC_FIELDS}},['photo_ids'],True)
tool('list_collections','Collections, smart collections and sets with id, kind and path; include_smart_rules adds smart rules.',{'include_smart_rules':B,**PAGE})
tool('list_folders','Catalog folders depth-first with photo counts, from the roots or parent (default depth 2).',{'parent':S,'depth':number(1,20,True),**PAGE})
tool('create_collection','Create a collection (kind=set: a collection set) and missing parent sets. Never deletes or merges.',{'name':S,'parent':S,'kind':enum('collection','set')},['name'],True)
for name,desc in [('add_to_collection','Add photos to a regular collection.'),('remove_from_collection','Remove photos from a regular collection (not from disk or catalog).')]:
 tool(name,desc,{'collection_name':S,'photo_ids':REFS},['collection_name','photo_ids'],True)
tool('get_collection_photos','Page the photos of a collection.',{'collection_name':S,**PAGE,**FIELDS},['collection_name'])
tool('delete_collection','Delete a collection or an empty collection set; photos stay.',{'collection_name':S},['collection_name'],True)
tool('set_keywords','Add or remove keywords; missing ones are created unless create_missing=false. A leaf name removes every matching keyword from these photos; Parent|Child paths are exact.',{'photo_ids':REFS,'add_keywords':array(S),'remove_keywords':array(S),'create_missing':B},['photo_ids'],True)
tool('list_keywords','Keyword paths, synonyms and export flags; filter by parent or query.',{'parent':S,'query':S,'paths_only':B,**PAGE})
tool('rename_keyword','Rename one unambiguous keyword; sibling collisions are rejected.',{'keyword':S,'new_name':S},['keyword','new_name'],True)
tool('set_rating','Set 1-5 stars; 0 clears.',{'photo_ids':REFS,'rating':number(0,5,True)},['photo_ids','rating'],True)
tool('set_flag','Set pick, reject or none.',{'photo_ids':REFS,'flag':enum('pick','reject','none')},['photo_ids','flag'],True)
tool('import_photos','Import a file or folder (recursive unless recursive=false); copy_to copies and keeps subfolders. Paths must be inside allowed roots.',{'source_path':S,'copy_to':S,'collection_name':S,'recursive':B},['source_path'],True,backend='companion')
tool('export_photos','Start an export job; poll get_job and do not repeat on a client timeout. strip_gps defaults true; format=original needs strip_gps=false.',{'photo_ids':REFS,'destination':S,**EXPORT},['photo_ids','destination'],True,backend='companion')
tool('export_photo_metadata','Write metadata as JSON inside an allowed root; no overwrite unless overwrite=true.',{'photo_ids':REFS,'destination':S,'overwrite':B,'profile':enum('labels','summary','full'),'include_develop':B},['destination'],True)
tool('list_develop_presets','Without arguments: preset folders with counts. With folder and/or query (name substring): presets with uuid.',{'folder':S,'query':S,**PAGE})
tool('get_develop_preset','Inspect a preset: affected setting groups, explicit zeros and unchecked fields. include_settings=false omits the full settings. Omitted fields are not resets.',{**SELECT,'include_settings':B},anyOf=CHOICE)
tool('compare_develop_presets','Diff two presets, ignoring mask and correction IDs.',{'base':SELECTOR,'candidate':SELECTOR},['base','candidate'])
tool('create_develop_preset','Save the named Develop keys of a photo as a new plugin checkpoint (never overwrites). Returns the stored settings and settings_verified.',{'photo_id':REF,'preset_name':S,'settings':dict(KEYS,wire=dict(type='array',items={'type':'string'},description='Key names as in set_develop_settings.'))},['photo_id','preset_name','settings'],True)
tool('export_develop_preset','Copy a preset file to a folder, same format, no overwrite.',{**SELECT,'destination_dir':S,'filename':S},['destination_dir'],True,anyOf=CHOICE)
tool('apply_develop_preset','Apply a preset to photos with readback of changed keys.',{'photo_ids':REFS,**SELECT,**SAFE,'chunk_size':number(1,100,True),'allow_partial':B,**DETAIL},['photo_ids'],True,anyOf=CHOICE)
tool('copy_develop_settings','Copy all settings of source_id, or only the keys in settings, to target_ids.',{'source_id':REF,'target_ids':REFS,'settings':dict(KEYS,wire=dict(type='array',items={'type':'string'})),**SAFE,'chunk_size':number(1,100,True),'allow_partial':B,**DETAIL},['source_id','target_ids'],True)
OFFSETS=dict(type='object',additionalProperties=True,minProperties=1,wire=dict(type='object',description='Photo ID to exposure stops (-5..5) added to the final Exposure2012 of that photo.'))
EDIT=obj({'photo_ref':REF,'photo_ids':REFS,'settings':SETTINGS,'relative':B,'exposure_offsets':OFFSETS,'expected_settings':SAFE['expected_settings']},['settings'],anyOf=one_of('photo_ref','photo_ids'))
tool('set_develop_settings','Write Develop settings with readback; each write is one History step. One photo: photo_id + settings. Several: edits, each item photo_ref (one) or photo_ids (same settings for all), up to 1000 photos, each photo once. relative=true adds every value to the current one, clamped. Results group photos with identical outcome.',{'photo_id':REF,'settings':dict(SETTINGS,wire=dict(type='object',description=dense())),'relative':B,'edits':array(EDIT),**SAFE,'chunk_size':number(1,100,True),'allow_partial':B,**DETAIL},write=True,anyOf=[{'required':['photo_id','settings'],'not':{'required':['edits']}},{'required':['edits'],'not':{'anyOf':[{'required':[key]} for key in ['photo_id','settings','expected_settings','relative']]}}])
tool('resolve_photo','Resolve a path, filename or ID to every match, virtual copies included; no edits.',{'photo_id':REF,**PAGE,**FIELDS},['photo_id'])
tool('get_develop_settings','Develop state of photo_id or up to 100 photo_ids: a summary and the keys that differ from defaults. keys returns exactly those keys; detail=true returns full state (4 MiB budget). Reuse state from capture_edit_baseline or a write instead of rereading.',{'photo_id':REF,'photo_ids':array(REF,hi=100),'keys':array(string(1,128),hi=200),'allow_partial':B,**DETAIL},anyOf=one_of('photo_id','photo_ids'))
tool('create_snapshot','Create a named Develop snapshot (never replaces one).',{'photo_id':REF,'name':S},['photo_id','name'],True)
SNAP_ID=string(1,256)
tool('list_snapshots','Develop snapshots of a photo with snapshot_id and name.',{'photo_id':REF},['photo_id'])
tool('apply_snapshot','Restore a photo to a snapshot from list_snapshots (replaces its Develop settings), with readback.',{'photo_id':REF,'snapshot_id':SNAP_ID,**SAFE,**DETAIL},['photo_id','snapshot_id'],True)
tool('delete_snapshot','Delete one snapshot; settings stay. Only when the user asked: confirm=true.',{'photo_id':REF,'snapshot_id':SNAP_ID,'confirm':dict(type='boolean',enum=[True])},['photo_id','snapshot_id','confirm'],True)
AUTO_ON=[{'properties':{'tone':dict(type='boolean',enum=[True])},'required':['tone']},{'properties':{'white_balance':dict(type='boolean',enum=[True])},'required':['white_balance']}]
tool('apply_auto_adjustments','Lightroom Auto tone and/or Auto white balance on photo_id or photo_ids, flattened to concrete values; returns changed keys. Nothing changed means Lightroom kept the values: inspect, do not retry.',{'photo_id':REF,'photo_ids':array(REF,hi=100),'tone':B,'white_balance':B,'snapshot':B,'allow_partial':B,**DETAIL},write=True,anyOf=[{**b,'anyOf':AUTO_ON} for b in one_of('photo_id','photo_ids')])
# Built-in looks live in Looks.lua; the enum and compact list are read from its id/name/description lines.
import re
LOOKS=re.findall(r"\{id='([a-z0-9-]+)',name='[^']+',description='([^']+)'",(ROOT/'plugin/LightroomMCP.lrplugin/Looks.lua').read_text())
tool('apply_look','Apply a built-in look (curves, HSL, Color Grading, grain, vignette) to photo_id or photo_ids; never touches exposure, white balance, basic tone, crop, detail or masks. amount 0 removes, 100 default, 150 max. Looks: '+'; '.join(f'{i} ({d})' for i,d in LOOKS)+'.',{'photo_id':REF,'photo_ids':REFS,'look':enum(*[i for i,_ in LOOKS]),'amount':number(0,150,True),**SAFE,'chunk_size':number(1,100,True),'allow_partial':B,**DETAIL},['look'],True,anyOf=one_of('photo_id','photo_ids'))
tool('get_job','Read an export or decision job, or a Lightroom operation ID, with progress.',{'job_id':S},['job_id'],backend='companion',catalog=False)
tool('list_jobs','Recent export and decision jobs.',{'limit':number(1,100,True)},backend='companion',catalog=False)
tool('cancel_job','Cancel an export between stages; exported files stay.',{'job_id':S},['job_id'],True,backend='companion',catalog=False)
LOCAL_KEYS='local_Exposure local_Contrast local_Highlights local_Shadows local_Whites local_Blacks local_Temperature local_Tint local_Texture local_Clarity local_Dehaze local_Saturation local_Hue local_Sharpness local_LuminanceNoise local_Moire local_Defringe local_ToningHue local_ToningSaturation local_Amount local_Grain local_RefineSaturation'.split()
LOCAL_SETTINGS=obj({key:number(-1000,1000) for key in LOCAL_KEYS},minProperties=1,wire=dict(type='object',description='Keys: '+' '.join(k[6:] for k in LOCAL_KEYS)+', each prefixed local_. Ranges from get_mask_settings.'))
MASK={'photo_id':REF,'mask_id':string(1,256)}
CENTER={'center_x':number(-2,3),'center_y':number(-2,3),'angle':number(-180,180)}
RADIAL=obj({'type':enum('radial'),**CENTER,'width':number(.001,4),'height':number(.001,4),'feather':number(0,100)},['center_x','center_y','width','height','angle','feather'])
LINEAR=obj({'type':enum('linear'),**CENTER,'feather':number(.001,4)},['center_x','center_y','angle','feather'])
GEOMETRY={'anyOf':[RADIAL,LINEAR],'description':'Fractions of the displayed photo (after crop): x 0 left..1 right, y 0 top..1 bottom; radial width/height as fractions, feather 0..100. Linear: angle 0 strongest at top, positive turns clockwise; feather = fade length as a fraction of height.'}
SPACE={'space':enum('displayed','native')}
UI_NOTE=' Selects the photo and opens Develop; do not use Lightroom during the call.'
MASK_NOTE=' Selects the photo and opens Develop.'
tool('list_masks','Masks, their tools and radial/linear geometry.'+MASK_NOTE,{'photo_id':REF,**SPACE},['photo_id'])
tool('get_mask_settings','One mask\'s local values, ranges and geometry.'+MASK_NOTE,{**MASK,**SPACE},['photo_id','mask_id'])
PARTS=('subject','sky','background','people','luminance_range','color_range','depth_range')
tool('create_mask','Create an AI mask (subject, sky, background; people = all people, LrC 12+), a luminance/color/depth range mask (starts at Lightroom defaults; depth needs depth data), or a radial/linear mask (needs geometry; neutral until set_mask_settings). With mask_id and operation, add/subtract/intersect a non-geometric part.'+MASK_NOTE,{'photo_id':REF,'mask_type':enum(*PARTS,'radial','linear'),'geometry':GEOMETRY,'mask_id':MASK['mask_id'],'operation':enum('add','subtract','intersect'),**SPACE,**SAFE},['photo_id','mask_type'],True,anyOf=[{'properties':{'mask_type':enum(*PARTS)}},{'properties':{'mask_type':enum('radial','linear')},'required':['geometry']}])
tool('set_mask_geometry','Move, resize, rotate or feather a radial/linear mask; expected_geometry is the geometry as read.'+MASK_NOTE,{**MASK,'geometry':GEOMETRY,'expected_geometry':dict(GEOMETRY,wire={'type':'object'}),**SPACE,'snapshot':B},['photo_id','mask_id','geometry','expected_geometry'],True)
tool('set_mask_settings','Set the given local adjustments of one mask, with readback.'+MASK_NOTE,{**MASK,'settings':LOCAL_SETTINGS,**SAFE},['photo_id','mask_id','settings'],True)
tool('delete_mask','Delete one mask.'+MASK_NOTE,{**MASK,'snapshot':B},['photo_id','mask_id'],True)
tool('invert_mask','Toggle inversion of one mask; never retry blindly.'+MASK_NOTE,{**MASK,'snapshot':B},['photo_id','mask_id'],True)
P100=number(0,100)
tool('set_lens_blur','Lens Blur (LrC 13.3+); only given values change, none reads state.'+UI_NOTE,{'photo_id':REF,'active':B,'amount':P100,'cat_eye':P100,'highlights_boost':P100,'focal_range':obj({'near':P100,'far':P100},['near','far']),'bokeh':enum('Circle','SoapBubble','Blade','Ring','Anamorphic'),**SAFE},['photo_id'],True)
tool('apply_denoise','Apply AI Denoise or change its amount (LrC 15+).'+UI_NOTE,{'photo_id':REF,'amount':number(1,100,True),**SAFE},['photo_id','amount'],True)
SPOT={'photo_id':REF,'spot_index':number(1,100000,True)}
SPOT_SAFE={'expected_spot':dict(type='object',additionalProperties=True),'snapshot':B}
tool('open_cleanup_tool','Open the red-eye, pet-eye, heal, clone or Remove tool for the user to draw; creates nothing. Lightroom 14.1+.'+UI_NOTE,{'photo_id':REF,'tool':enum('red_eye','pet_eye','heal','clone','heal_patchmatch')},['photo_id','tool'],True)
tool('list_cleanup_spots','Existing Remove/heal/clone spots (not red-eye). Lightroom 14.1+.'+UI_NOTE,{'photo_id':REF},['photo_id'])
tool('get_cleanup_spot','One cleanup spot; pass it back as expected_spot to edit or delete.'+UI_NOTE,SPOT,['photo_id','spot_index'])
tool('edit_cleanup_spot','Move a cleanup spot (and optionally its source) by SDK units, or switch heal/clone.'+UI_NOTE,{**SPOT,**SPOT_SAFE,'horizontal':number(-1000,1000),'vertical':number(-1000,1000),'move_source':B,'spot_type':enum('heal','clone')},['photo_id','spot_index','expected_spot'],True,anyOf=[{'required':['horizontal']},{'required':['vertical']},{'required':['spot_type']}])
tool('delete_cleanup_spot','Delete one cleanup spot after checking expected_spot.'+UI_NOTE,{**SPOT,**SPOT_SAFE},['photo_id','spot_index','expected_spot'],True)
tool('set_color_label','Set a color label; none clears it, custom text included. Returns the verified label.',{'photo_ids':REFS,'color':enum('red','yellow','green','blue','purple','none')},['photo_ids','color'],True)
tool('create_virtual_copy','Create one virtual copy per photo, optionally named; selection is restored.',{'photo_ids':array(REF,hi=100),'copy_name':string(1,256)},['photo_ids'],True)
DECISION=obj({'photo_ref':REF,'photo_ids':REFS,'rating':number(0,5,True),'flag':enum('pick','reject','none')},[],anyOf=[{'anyOf':[{'required':['rating']},{'required':['flag']}],'not':{'anyOf':[{'required':['photo_ref','photo_ids']},{'not':{'anyOf':[{'required':['photo_ref']},{'required':['photo_ids']}]}}]}}])
tool('apply_photo_decisions','Plan ratings and flags; each item has photo_ref or photo_ids (same decision for all). dry_run (default) returns a plan grouped by change; after the user reviews it, apply with dry_run=false, job_id and plan_hash only.',{'decisions':array(DECISION,1,1000,False),'dry_run':B,'allow_partial':B,'job_id':S,'plan_hash':S},write=True,backend='companion')
COMPARISON_ID=string(36,36)
FRAME_ID=string(36,36)
tool('capture_edit_baseline','Before editing: save the preview and Develop state as the fixed Initial and return image, non-default settings, edit_preferences and comparison_id in one call. Keep the ID for the session; Initial includes existing edits. Not an undo snapshot; expires after 24 h.',{'photo_id':REF,'size':number(256,1600,True),'mode':enum('auto','fast','fresh')},['photo_id'],backend='companion')
tool('compare_photo_edit','Show Initial / Previous accepted / Current panels with candidate_id, accepted_id and changed keys. Call after a meaningful pass, not each slider; changes nothing.',{'comparison_id':COMPARISON_ID,'mode':enum('auto','fast','fresh')},['comparison_id'],backend='companion')
tool('accept_edit_comparison','Keep a candidate judged successful as the Previous accepted reference (expected_accepted_id from compare_photo_edit). Changes no photo.',{'comparison_id':COMPARISON_ID,'candidate_id':FRAME_ID,'expected_accepted_id':FRAME_ID},['comparison_id','candidate_id','expected_accepted_id'],write=True,backend='companion')
T[-1]['annotations']['destructiveHint']=False
tool('create_contact_sheet','One JPEG grid with cell-to-photo references, from previews (unverified freshness). Pass resolved photo_refs, or use_selection=true; continue pages with sheet_id (60 minutes). Never infer identity from position.',{'photo_refs':array(REF,1,10000),'use_selection':B,'sheet_id':S,'page':number(0,10000,True),'page_size':number(1,36,True),'preview_mode':enum('auto','fast','fresh'),'columns':number(2,6,True),'show_filenames':B,'show_ratings':B,'show_flags':B,**DETAIL},backend='companion')
tool('analyze_photos','Measure exposure, focus, near-duplicates and scene/edit groups for up to 200 photos without images; inspect one representative per group. Members get o, the exposure offset in stops to match the representative. detail=true returns full numbers.',{'photo_ids':array(REF,1,200),'include':array(enum('exposure','sharpness','duplicates','scenes'),1,4),'detail':B},['photo_ids'],backend='companion')
tool('match_reference','Match photos to reference photos or JPEGs (allowed roots), measured locally; changes only Exposure, Contrast, Temperature/Tint, Vibrance/Saturation and shadow/highlight Color Grading, re-measuring up to 3 times. Best for similar scenes; review.',{'photo_ids':array(REF,1,20),'reference_ids':array(REF,1,5),'reference_files':array(S,1,5),'strength':number(0,100,True),'suggest_only':B,**SAFE,**DETAIL},['photo_ids'],True,backend='companion',anyOf=[{'required':['reference_ids']},{'required':['reference_files']}])
# Rust embeds these same plugin files; keep only one generated schema copy.
PLUGIN=ROOT/'plugin/LightroomMCP.lrplugin'
PLUGIN.joinpath('tools.json').write_text(json.dumps(T,indent=2)+'\n')
PLUGIN.joinpath('develop.json').write_text(json.dumps(dict(obj(D,minProperties=1),properties={k:dict(v,neutral=NEUTRAL[k]) if k in NEUTRAL else v for k,v in D.items()}),indent=2)+'\n')
print(f'{len(T)} tools; {len(D)} Develop keys')

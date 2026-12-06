local B=require 'Bridge'
local Tasks=import 'LrTasks'
local View=import 'LrView'
local Preferences=require 'EditPreferences'
local sessions={}
local labels={starting='Starting…',idle='Ready',completed='Ready',working='Processing requests',receipt_already_exists='Ready',
    blocked_by_claim='Needs attention: an unfinished operation requires review',
    blocked_by_invalid_receipt='Needs attention: an operation receipt is invalid',error='Needs attention'}
local function refresh(properties)
    local state=_G.LightroomMCPWorker or {}
    properties.bridgeStatus='Lightroom connection: '..(state.running and (labels[state.status] or 'Running') or 'Stopped')
    if state.status=='working' then properties.bridgeStatus=properties.bridgeStatus..' ('..tostring(state.activeCount or 1)..')' end
    properties.bridgeError=state.error or ''
    properties.connectionAction=state.running and 'Check connection' or 'Reconnect'
end
local function check(properties)
    if properties.checking then return end
    local session=sessions[properties]
    properties.checking=true
    properties.canCheck=false
    properties.serverStatus='Checking MCP server…'
    Tasks.startAsyncTask(function()
        local ok,result=Tasks.pcall(function()return B.native('doctor',{},5)end)
        if sessions[properties]~=session then return end
        properties.serverStatus=ok and 'MCP server running — ready for Codex, Claude, and other local MCP clients.'
            or 'MCP server not responding. Open your AI assistant with Lightroom MCP enabled, then check again.'
        properties.serverDetail=ok and ('Last checked: '..os.date('%H:%M:%S')..' · Local connection · No network port required') or tostring(result)
        properties.checking=false
        properties.canCheck=true
        refresh(properties)
    end)
end
return {
    startDialog=function(properties)
        local session={};sessions[properties]=session
        properties.checking=false;properties.canCheck=true
        properties.serverDetail=''
        refresh(properties)
        check(properties)
        Tasks.startAsyncTask(function()
            while sessions[properties]==session do
                refresh(properties)
                Tasks.sleep(.5)
            end
        end)
    end,
    endDialog=function(properties)sessions[properties]=nil end,
    sectionsForTopOfDialog=function(f,properties)
        refresh(properties)
        return {{title='Lightroom MCP '..require('Util').VERSION,bind_to_object=properties,
            f:static_text{title=View.bind('serverStatus'),fill_horizontal=1,wrap=true,width_in_chars=70,height_in_lines=2},
            f:static_text{title=View.bind('serverDetail'),fill_horizontal=1,wrap=true,width_in_chars=70,height_in_lines=2},
            f:push_button{title=View.bind('connectionAction'),enabled=View.bind('canCheck'),action=function()
                if not (_G.LightroomMCPWorker or {}).running then B.start();refresh(properties) end
                check(properties)
            end},
            f:static_text{title=View.bind('bridgeStatus'),fill_horizontal=1,wrap=true,width_in_chars=70},
            f:static_text{title=View.bind('bridgeError'),fill_horizontal=1,wrap=true,width_in_chars=70,height_in_lines=2},
            f:static_text{title='Start here: select photos in Lightroom, open your AI assistant, and ask what you want to do.',fill_horizontal=1,wrap=true,width_in_chars=70,height_in_lines=2},
            f:static_text{title='Try: “Pick the best photos.”\n“Edit these naturally.”\n“Make the colors consistent.”',fill_horizontal=1,wrap=true,width_in_chars=70,height_in_lines=3},
            f:static_text{title='No commands to memorize. Keep Lightroom open while your assistant works.',fill_horizontal=1,wrap=true,width_in_chars=70,height_in_lines=2},
        },{title='Editing preferences',
            f:checkbox{title='Create recovery snapshots before edits',value=View.bind{key='automaticSnapshots',bind_to_object=Preferences.prefs()}},
            f:checkbox{title='Automatically check for conflicting edits',value=View.bind{key='automaticConflictChecks',bind_to_object=Preferences.prefs()}},
            f:static_text{title='Check for changes during global edit preparation. Explicit tool preconditions and local edit targeting are always respected.',wrap=true,width_in_chars=70,height_in_lines=2},
            f:checkbox{title='Final visual review',value=View.bind{key='finalVisualReview',bind_to_object=Preferences.prefs()}},
            f:static_text{title='Ask your assistant to inspect a final preview (cached pixels may lag edits) before handing back. Leave off for human review. Changes apply to new requests without restarting.',wrap=true,width_in_chars=70,height_in_lines=2},
        }}
    end,
}

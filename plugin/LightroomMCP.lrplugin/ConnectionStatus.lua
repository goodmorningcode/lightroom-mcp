local B=require 'Bridge'
local Tasks=import 'LrTasks'
local Dialogs=import 'LrDialogs'
B.start()
Tasks.startAsyncTask(function()
    local ok,result=Tasks.pcall(function()return B.native('doctor',{},5)end)
    Dialogs.message('Lightroom MCP',ok and 'MCP server running. Select photos in Lightroom, then ask your connected AI assistant: “Pick the best photos” or “Edit these naturally.” Keep Lightroom open while it works.' or tostring(result),ok and 'info' or 'warning')
end)

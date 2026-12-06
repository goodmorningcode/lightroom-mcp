-- Cooperative tasks acquire every resource together: no partial-lock deadlocks.
local L={}
function L.conflict(a,b)
    if a.bypass or b.bypass then return false end
    if a.ui and b.ui then return true end
    if not a.write and not b.write then return false end
    if a.global or b.global then return true end
    for key in pairs(a.keys) do if b.keys[key] then return true end end
    return false
end
function L.available(active,resources)
    for _,op in pairs(active) do if L.conflict(op.resources,resources) then return false end end
    return true
end
return L

local Prefs=import 'LrPrefs'
local P={}
function P.prefs()
    local prefs=Prefs.prefsForPlugin()
    for _,key in ipairs({'automaticSnapshots','automaticConflictChecks','finalVisualReview'}) do
        if prefs[key]==nil then prefs[key]=false end
    end
    return prefs
end
function P.snapshot(args)
    if args.snapshot~=nil then return args.snapshot end
    return P.prefs().automaticSnapshots==true
end
function P.status()
    local prefs=P.prefs()
    return {automatic_snapshots=prefs.automaticSnapshots==true,
        automatic_conflict_checks=prefs.automaticConflictChecks==true,
        final_visual_review=prefs.finalVisualReview==true}
end
return P

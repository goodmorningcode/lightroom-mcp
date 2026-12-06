local count=0
for _,path in ipairs(arg) do
    local fn,err=loadfile(path)
    assert(fn,err);count=count+1
end
print(string.format('Lua syntax: %d files parsed',count))

-- Run from the rePoser root with Lua 5.4. No Rebirth process or save is used.
local dispatch, scrub, reply
function RegisterStudioConsole(fn) dispatch = fn end
function RegisterMailbox() end
function BindStudioHotkey() end
function RunOnGameThread(fn) fn() end
function Repeat(period, fn) if period == 16 then scrub = fn end end
function FName(path) return path end
function FindClass() end
local function object(t)
    t.IsValid = function() return true end
    return t
end
local world = object({GetAddress = function() return 99 end})
local function getWorld() return world end
function GetPlayerController() return object({GetWorld = getWorld, Pawn = object({})}) end
function FindObject() end
function Delay() end

local id = "EV_GOLDE_0020"
local asset = "/Game/Cut/Game/8400-GOLDE/" .. id .. "/" .. id .. "." .. id
local function time(n)
    return {Time={FrameNumber={Value=n}}, Rate={Numerator=30000, Denominator=1001}}
end
local player = object({
    GetWorld=getWorld, GetFullName=function() return "EndCinemaSequencePlayer Test" end,
    GetStartTime=function() return time(-10) end, GetEndTime=function() return time(290) end,
    GetCurrentTime=function(self) return time(self.frame) end,
    IsPlaying=object({}), IsPaused=object({}), JumpToFrame=object({}),
    Play=function(self) self.mode="playing" end, Pause=function(self) self.mode="paused" end,
    Stop=function(self) self.mode="stopped" end, frame=0,
    PlaybackSettings={bPauseAtEnd=false,bRestoreState=false},
})
local function method(fn) return setmetatable(object({}),{__call=fn}) end
player.IsPlaying = method(function(_,self) return self.mode=="playing" end)
player.IsPaused = method(function(_,self) return self.mode=="paused" end)
local jumps=0
player.JumpToFrame = method(function(_,self,t) jumps=jumps+1; self.frame=t.FrameNumber.Value end)
player.Sequence=object({GetFullName=function() return "EndCinemaSequence "..asset end})
local candidates={player}
function FindObjects(name)
    if name=="LevelSequencePlayer" then return candidates end
    return {}
end
local file = assert(io.open("native/studio.lua"))
local code = file:read("a")
file:close()
local seek
local openFile = io.open
io.open = function(path, mode)
    if path == "mock/cutscene-levels.tsv" then
        -- No map group used here has far land, so give the scene's group one.
        local source=assert(openFile("data/cutscene-levels.tsv",mode))
        local text=source:read("a")
        source:close()
        local group=assert(text:match("\n"..id.."\t[^\t]+\t[^\t]+\t(%d+)\t"))
        local file=assert(io.tmpfile())
        local changed,count=text:gsub("(\n@"..group.."\t[^\r\n]+)","%1,2350-GOLDS_Terrain_FarLand")
        assert(count==1)
        file:write(changed)
        file:seek("set",0)
        return file
    end
    if path == "mock/cutscene-dependencies.tsv" then return openFile("data/cutscene-dependencies.tsv",mode) end
    if path == "mock/cutscene-fades.tsv" then
        local source=assert(openFile("data/cutscene-fades.tsv",mode))
        local text=source:read("a"):gsub("EV_MIDGR_6170[^\n]*\n","")
        source:close()
        local file=assert(io.tmpfile())
        file:write(text)
        for _, fade in ipairs({"5 1 1 0 white","40 1 0 30 white","5000 0 1 60 black"}) do
            file:write("EV_MIDGR_6170 "..fade.."\n")
        end
        file:seek("set",0)
        return file
    end
    if path == "mock/cutscene-music.tsv" then return openFile("data/cutscene-music.tsv",mode) end
    if path == "mock/cutscene-jumps.tsv" then return openFile("data/cutscene-jumps.tsv",mode) end
    if path == "mock/cutscene-attachments.tsv" then
        local source=assert(openFile("data/cutscene-attachments.tsv",mode))
        local file=assert(io.tmpfile())
        file:write(source:read("a"))
        source:close()
        local visibility=" 0=0,30=1,75=0,90=1,150=0\n"
        file:write(id.." 30 cut_prop Npc Right",visibility,id.." 90 cut_prop Other Left",visibility,
            id.." 150 cut_prop Other None",visibility)
        file:seek("set",0)
        return file
    end
    if path:find("seek.tsv.reading",1,true) then return {read=function() return seek end,close=function() end} end
    assert(mode=="w" and path:find("portrait-studio-reply.tsv",1,true),path)
    return {write=function(_,...) reply=table.concat({...}); return true end,close=function() return true end}
end
os.rename=function() return seek~=nil end
os.remove=function() return true end
assert(load(code,"@mock/studio.lua"))()
local function request(cmd, expected)
    reply=nil
    assert(dispatch("rfportrait_studio 42 "..cmd))
    assert(reply and reply:find("42\t"..(expected or "ok").."\n",1,true),reply or "missing reply")
    return reply
end
assert(request("cutscene "..id):find("waiting"))
player:Play()
local root=asset
player.GetWorld=function() return object({}) end
assert(request("status"):find("waiting") and player:IsPlaying())
player.GetWorld=getWorld
asset="/Game/Cut/Game/other/EV_CORLE_0500.EV_CORLE_0500"
assert(request("status"):find("waiting") and player:IsPlaying())
asset=root
candidates={player,player}
assert(request("status"):find("multiple") and player:IsPlaying())
candidates={player}
player.frame=-10
assert(request("status"):find("0.000000\t10.010000\tpaused\t"..id,1,true))
request("play")
assert(player:IsPlaying())
seek="41\t1.001"
scrub()
assert(player:IsPlaying())
seek="42\t1.001"
scrub()
assert(player:IsPaused() and player.frame==20)
request("seek 10.01")
assert(player.frame==289)
request("play")
assert(player.frame==-10 and player:IsPlaying())
request("pause")
request("end_studio")
assert(player:IsPlaying())
player:Pause()
request("cutscene current")
request("play")
request("end_studio")
assert(player:IsPaused())
request("cutscene current")
player:Stop()
request("status","error")
request("end_studio")
assert(player.mode=="stopped")
-- Rebirth may reuse the player for another sequence during a transition.
player:Play()
request("cutscene current")
assert(player:IsPaused())
asset="/Game/Cut/Game/other/EV_CORLE_0500.EV_CORLE_0500"
local originalFrame=player.frame
request("seek 5","error")
request("end_studio")
assert(player:IsPaused() and player.frame==originalFrame)
local class=object({})
local data=object({
    GetFullName=function() return "DataTable "..id.."_IDTable" end,
    IsA=function(_,cls) return cls==class end,
})
local npc={ToString=function() return "Npc" end}
local costume, spawnedVariant, spawnedName
local loader=object({FindActorFromWorld=method(function(_,self,name)
    if name==npc and costume then
        return object({GetFullName=function() return "PC0004_00_Standard_C /Game/Level/Game/EndGame" end})
    end
    if name=="Cloud" then return object({}) end
end)})
local function castAsset(path)
    if path=="/Script/EndGame.Default__EndLevelLoader" then return loader end
    if path=="/Script/Engine.DataTable" then return class end
    if path=="/Game/Cut/Game/8400-GOLDE/"..id.."/IDTable/"..id.."_IDTable."..id.."_IDTable" then return data end
end
FindObject=castAsset
local borrowed=false
local castSize=3
local function castRequest(action,obj,region,index,alias)
    assert(obj==data)
    if action=="castSpec" then return 1,{ToString=function() return costume end} end
    if action=="cast" then
        if not index then return castSize end
        if index==0 or index>2 then return 0 end
        if index==2 then return 1,"Cloud" end
        assert(index==1 and not borrowed)
        return 1,npc
    end
    assert(index==1 and region==npc)
    if action=="spawnCast" then
        spawnedName=alias
        spawnedVariant=costume
        borrowed=true
        return 1
    end
    assert(borrowed and spawnedName==alias)
    borrowed=false
    return 1
end
local ready, loaded, releases = false, false, 0
function CinematicRequest(key, action,obj,region,index)
    if action == "stageCamera" or action == "stageBattle" then return 0 end
    if action=="cast" or action=="spawnCast" or action=="restoreCast" then return castRequest(action,obj,region,index) end
    if action == "pending" then return 0 end
    if key ~= id and action == "loaded" then return 1 end
    assert(key == id)
    if action == "listed" or action == "ended" then return 1 end
    if action == "loaded" then return loaded and 1 or 0 end
    if action == "load" then assert(not loaded); loaded=true; return 123 end
    if action == "ready" then return ready and 1 or 0 end
    if action == "play" then assert(ready and loaded); player:Play(); return 1 end
    if action == "release" then assert(loaded); releases=releases+1; loaded=false; return 123 end
    error(action)
end
local launch = "cutscene "..id.." start"
request(launch, "error")
player:Stop()
asset=root
assert(request(launch):find("loading"))
local clock = os.time
os.time = function() return clock() + 61 end
assert(request("status","error"):find("could not finish staging"))
os.time = clock
request("end_studio")
assert(releases==1 and not loaded and not borrowed)
assert(request(launch):find("loading"))
ready=true
assert(request("status"):find("playing"))
request("seek 1.001")
assert(player.frame==20 and player:IsPaused())
request("end_studio")
assert(not player:IsPlaying() and not player:IsPaused() and releases==2)
player:Stop()
loaded=true
request(launch)
request("end_studio")
assert(loaded and releases==2)
-- Launch from another region, retaining a layer already owned by the game.
player:Stop()
local streams, tables, outstanding = {}, {}, 0
local retained = "2350-GOLDS_Terrain_Strip"
local registered = false
local menu = object({
    HideFieldMenu=method(function(_,self) self.hidden=true end),
    ShowFieldMenu=method(function(_,self) self.hidden=false end),
    BPHideNavimap=method(function(_,self) self.mapHidden=true end),
    BPShowNavimap=method(function(_,self) self.mapHidden=false end),
})
local function skyActor(sky, hidden)
    return object({
        GetWorld=getWorld, bHidden=hidden,
        GetFullName=function() return "/0001-WORLD/Layout/Lighting/0001-WORLD_"..sky end,
        SetActorHiddenInGame=function(self,v) self.bHidden=v end,
    })
end
local sun, night, hidden = skyActor("GrassSky_Morning",false), skyActor("GoldSky_Night",false), skyActor("GrassSky_Morning",true)
local reflection=skyActor("GrassSky_Morning_Reflection",false)
local lateSun=skyActor("JunonSky_Day",false)
local fieldGrade=skyActor("GrassSky_Morning",false)
local disabledGrade=skyActor("GrassSky_Morning_Disabled",false)
local sceneGrade=skyActor("GoldSky_Night",false)
fieldGrade.bEnabled,disabledGrade.bEnabled,sceneGrade.bEnabled=true,false,true
local arrived=false
local find = FindObjects
local scans = 0
local refresh, handoffs = nil, 0
local reevaluate
function Delay(ms, fn)
    if ms==90 or ms==550 or ms==15 then reevaluate=fn; return end
    if ms==250 then refresh=fn; return end
    if ms==180 then
        assert(player:IsPlaying() and player.frame==288 and player.PlaybackSettings.bPauseAtEnd)
        player.frame=289
        player:Pause()
        handoffs=handoffs+1
    end
    if ms==180 or ms==150 or ms==750 or ms==500 then fn() end
end
local manager=object({GetCameraLocation=function() return {X=10,Y=0,Z=0} end})
local settings={ExposureBias=0,bOverride_ExposureBias=false}
manager.ViewTarget={Target=object({CameraComponent=object({PostProcessSettings=settings})})}
local pawn=object({
    GetWorld=getWorld, GetAddress=function() return 103 end, CharacterMovement=object({}),
    K2_GetActorLocation=method(function() return {X=0,Y=0,Z=0} end),
    K2_GetActorRotation=function() return {Pitch=0,Yaw=-118.809,Roll=0} end,
})
function GetPlayerController() return object({GetWorld=getWorld,Pawn=pawn,PlayerCameraManager=manager}) end
local function terrain(stem)
    local actor=skyActor("",false)
    actor.GetAddress=function() return stem end
    actor.GetFullName=function() return "MassiveEnvironmentActor /Game/Level/Game/Field/Test/Layout/"..stem.."_Strip.Test" end
    return actor
end
local foreign, owned=terrain("Foreign_Terrain"),terrain("2350-GOLDS_11Grass_Terrain")
local proxy=object({GetWorld=getWorld,GetActorBounds=function(_,_,p,e)
    p.X=10
    e.X,e.Y,e.Z=5,5,5
end})
local streamed=false
local terrainClass=object({})
local terrainScans=0
local terrainList={owned,foreign}
function FindClass(name)
    if name=="MassiveEnvironmentActor" then return terrainClass end
    return object({name=name})
end
local gameplay=object({GetAllActorsOfClass=function(_,controller,class,out)
    assert(controller:GetWorld()==world)
    local list=class==terrainClass and terrainList or FindObjects(class.name)
    for i,actor in ipairs(list) do out[i]=actor end
end})
-- The field copy of the ocean belongs to the player's region. Only the copy
-- streamed for the scene should appear.
local seaPath="/Game/Level/Game/Field/0001-WORLD/Layout/0001-WORLD_Sea"
local function oceanActor(suffix)
    local actor=skyActor("",true)
    actor.GetFullName=function() return "OceanActor "..seaPath..suffix..".0001-WORLD_Sea:PersistentLevel.Ocean" end
    return actor
end
local seaOffsets={}
local fieldOcean,sceneOcean=oceanActor(""),oceanActor("_LevelInstance_7")
function FindObjects(name)
    if name=="OceanActor" then return {fieldOcean,sceneOcean} end
    if name=="MassiveEnvironmentActor" then terrainScans=terrainScans+1; return terrainList end
    if name=="DirectionalLight" then return {sun,night,hidden,arrived and lateSun or nil} end
    if name=="PostProcessVolume" then return {fieldGrade,disabledGrade,sceneGrade} end
    if name=="SphereReflectionCapture" then return {reflection} end
    if name=="UserWidget" or name:match("^Startmenu") then scans=scans+1 end
    return find(name)
end
function FindObject(path)
    if path=="/Script/Engine.Default__GameplayStatics" then return gameplay end
    if path=="/Script/Engine.Default__LevelStreamingDynamic" then
        return object({LoadLevelInstance=method(function(_,_,_,path,at)
            if path==misplaced then
                assert(at.X==0 and at.Y==0 and at.Z==0)
                table.insert(direct,true)
                -- Still loading, so the scene must not start yet.
                return object({IsLevelVisible=function() return arrived end,SetShouldBeVisible=function() end,
                    SetShouldBeLoaded=function(_,v) assert(not v); table.remove(direct) end})
            end
            if path==seaPath then table.insert(seaOffsets,at) else assert(at.X==0 and at.Y==0) end
            assert(path==seaPath or path:find("/Lighting/") or path:match("/Layout/2350%-GOLDS_SQ%w+_Light$")
                or path:match("/Layout/2350%-GOLDS_SQ%w+_Terrain_Strip$"))
            return object({IsLevelVisible=function() return true end,SetShouldBeVisible=function() end,SetShouldBeLoaded=function() end})
        end)})
    end
    if streamed and path:find("/FarLand/",1,true) then return proxy end
    if castAsset(path) then return castAsset(path) end
    if path=="/Script/EndGame.Default__EndMenuAPI" then return menu end
    if path:match("^/Game/DataObject/Field/8400%-GOLDE/") then return object({path=path}) end
end
local markerOwner
local cameraResets={}
local stagedCamera
local cameraMask=3
local detachedBattle
local encounter = {ToString=function() return "TestEncounter" end}
function CinematicRequest(key,action,obj,region,ticket,alias)
    if action=="stageBattle" then
        assert(not detachedBattle)
        detachedBattle=key
        return 1,encounter
    end
    if action=="restoreBattle" then
        assert(detachedBattle==key and region==encounter and ticket==1)
        detachedBattle=nil
        encounter=nil -- A battle start can also have no named territory.
        return 1
    end
    if action=="stageCamera" then assert(not stagedCamera); stagedCamera=cameraMask; return cameraMask end
    if action=="restoreCamera" then assert(ticket==stagedCamera); stagedCamera=nil; return 1 end
    if action=="resetCamera" then
        assert(obj==manager and not next(streams))
        table.insert(cameraResets,ticket)
        return 1
    end
    if action=="hideMarkers" then assert(not markerOwner); markerOwner=key; return 1 end
    if action=="showMarkers" then assert(markerOwner==key); markerOwner=nil; return 1 end
    if action=="cast" or action=="castSpec" or action=="spawnCast" or action=="restoreCast" then return castRequest(action,obj,region,ticket,alias) end
    if action=="pending" then assert(ticket); return 0 end
    if action=="listed" then return registered and 1 or 0 end
    if action=="loaded" then return (key==retained or streams[key]) and 1 or 0 end
    if action=="register" then
        assert(region=="8400-GOLDE" and streams["8400-GOLDE_LP"])
        tables[obj]=true
        registered=true
        return 1
    end
    if action=="unregister" then
        assert(tables[obj] and not streams[id])
        tables[obj]=nil
        registered=next(tables)~=nil
        return 1
    end
    if action=="load" or action=="stream" then
        assert(key~="2350-GOLDS" and key~=retained and not streams[key])
        streams[key]=true
        outstanding=outstanding+1
        return 99
    end
    if action=="release" or action=="unstream" then
        assert(streams[key] and not (key=="8400-GOLDE_LP" and registered))
        streams[key]=nil
        return 99
    end
    if action=="ready" then return 1 end
    if action=="play" then assert(registered and streams[id]); player:Play(); return 1 end
    if action=="ended" then return 1 end
    error(action)
end
-- Exchange only rendered layers in this world. Reloading can replace actors
-- and reset their visibility before the field script runs again.
local layout="/Game/Level/Game/Field/Test/Layout/"
local function level(name)
    return object({GetWorld=getWorld, GetFullName=function() return "Level "..layout..name..".Test" end})
end
local hostVisible,hostLoaded=true,true
local hostLayer=object({
    IsLevelLoaded=function() return hostLoaded end,
    IsLevelVisible=function() return hostVisible end,
    SetShouldBeVisible=function(_,v) hostVisible=v end,
    SetShouldBeLoaded=function(_,v)
        hostLoaded=v
        if v then foreign.bHidden=true end
    end,
})
local baseFind=FindObjects
function FindObjects(name)
    if name=="Level" then return {level("Foreign_Terrain_Strip"),level(retained),
        level("AutoGenCollision/Floor_Terrain_Strip"),level("Town_Navigation_Mod")} end
    if name=="Actor" then return {foreign} end
    return baseFind(name)
end
-- The game accepts a map name even when it looks in the wrong folder. The map
-- then never joins the world, so load that one from its exact path.
misplaced="/Game/Level/Game/Field/2350-GOLDS/Layout/2350-GOLDS_61Interior_Terrain_Strip"
direct={}
arrived=false
local asked={}
local function shipped(class)
    return object({bHidden=true,GetWorld=getWorld,GetFullName=function() return class.." "..misplaced.."_LevelInstance_7.Test" end,
        SetActorHiddenInGame=function(self,v) self.bHidden=v end})
end
local land,tucked=shipped("MassiveEnvironmentActor"),shipped("StaticMeshActor")
-- A room's own maps ship with hidden scenery to reveal, and invisible walls to leave alone.
local function furnished(mesh)
    local actor=shipped("StaticMeshActor")
    actor.GetFullName=function() return "StaticMeshActor /Game/Level/Game/Field/2350-GOLDS/Layout/2350-GOLDS_SQEvent_Terrain_Strip_LevelInstance_8.Test" end
    actor.StaticMeshComponent=object({StaticMesh=object({GetFullName=function() return "StaticMesh /Game/Environment/"..mesh end})})
    return actor
end
local shelf,wall=furnished("Interior/Model/Shelf_01A.Shelf_01A"),furnished("Collision/Model/CL_2350_EventSheets_BlockAll.CL_2350_EventSheets_BlockAll")
local layoutFind=FindObjects
function FindObjects(name)
    if misplaced and name=="MassiveEnvironmentActor" then return {land} end
    if misplaced and name=="StaticMeshActor" then return {tucked,shelf,wall} end
    return layoutFind(name)
end
gameplay.GetStreamingLevel=method(function(_,_,_,path)
    if path==layout.."Foreign_Terrain_Strip" then return hostLayer end
    asked[path]=true
    if path==misplaced then return nil end
    return object({bShouldBeVisible=true,IsLevelVisible=function() return true end})
end)
request(launch)
assert(not hostVisible and not hostLoaded)
for _=1,20 do if #direct==0 then request("status") end end
assert(#direct==1 and asked[misplaced], "A missing map must be loaded by its full path")
for path in pairs(asked) do
    assert(not path:find("_Terrain_Grid_",1,true) and not path:match("_FarLand$"), path)
end
do
    -- The old field leaves memory before a fresh copy is requested.
    local find,delay,later,purges=FindObject,Delay,{},0
    local system=object({CollectGarbage=method(function() assert(not hostLoaded); purges=purges+1 end)})
    FindObject=function(path)
        if path=="/Script/Engine.Default__KismetSystemLibrary" then return system end
        return find(path)
    end
    Delay=function(ms,fn) if ms==100 then later[#later+1]=fn else delay(ms,fn) end end
    -- It comes back one layer at a time. Keep waiting while more of it appears.
    local visible,addressed=hostLayer.IsLevelVisible,gameplay.GetStreamingLevel
    local now,step,time0=0,0,os.time
    os.time=function() return now end
    hostLayer.IsLevelVisible=function() return hostVisible and step>6 end
    request("end_studio")
    assert(purges==1 and not hostLoaded)
    while #later>0 do
        step,now=step+1,now+4
        table.remove(later,1)()
        if step==5 then assert(#later>0 and foreign.bHidden, "A slow field must not be left hidden") end
    end
    assert(step>6)
    os.time,hostLayer.IsLevelVisible=time0,visible
    FindObject,Delay=find,delay
end
assert(hostVisible and hostLoaded and not foreign.bHidden and #direct==0)
arrived=true
-- Canceling before the scene starts leaves the camera where it was.
assert(#cameraResets==0)
assert(not next(streams) and not next(tables))
local previousLookup=loader.FindActorFromWorld
local stage=object({GetWorld=getWorld,SequencePlayer=player,GetFullName=function() return "Actor World.EV_GOLDE_1" end})
stage.LayoutOffsetComponent=object({owner=stage})
local function carrier()
    local actor=object({RootComponent=object({}),GetWorld=getWorld,GetAttachParentActor=function() return stage end,
        GetFullName=function() return "Actor World.Parent" end})
    actor.Mesh=object({owner=actor,DoesSocketExist=function(_,socket) return socket=="Left" or socket=="Right" end})
    return actor
end
local left,right=carrier(),carrier()
local prop=carrier()
prop.parent,prop.socket=stage,"None"
prop.bHidden=true
prop.SetActorHiddenInGame=function(self,h) self.bHidden=h end
prop.RootComponent.GetAttachSocketName=function() return {ToString=function() return prop.socket end} end
prop.GetAttachParentActor=function() return prop.parent end
prop.K2_AttachToComponent=method(function(_,self,mesh,socket)
    self.parent,self.socket=mesh.owner,socket
end)
local findSceneObjects=FindObjects
local extra=carrier()
extra.Mesh.bVisible=true
extra.Mesh.GetAddress=function() return 123 end
extra.Mesh.tick=false
extra.Mesh.VisibilityBasedAnimTickOption=3
extra.Mesh.bEnableUpdateRateOptimizations=true
extra.Mesh.IsComponentTickEnabled=function(self) return self.tick end
extra.Mesh.SetComponentTickEnabled=function(self,enabled) self.tick=enabled end
extra.Mesh.SetVisibility=function(self,value) self.bVisible=value end
extra.Mesh.GetOwner=function() return extra end
-- A jump can show an actor again without waking the parts the game stopped.
local components=0
local function castMember(asleep, inHand)
    local actor=carrier()
    actor.id="cast"..components
    actor.GetAddress=function() return actor.id end
    local function part(canTick, start)
        components=components+1
        local item=object({owner=actor,bVisible=true,awake=canTick and not asleep,wakes=0,
            id="component"..components,PrimaryComponentTick={bCanEverTick=canTick,bStartWithTickEnabled=start}})
        item.GetAddress=function() return item.id end
        item.GetOwner=function() return actor end
        item.IsComponentTickEnabled=function(self) return self.awake end
        item.SetComponentTickEnabled=function(self,v) self.awake=v; if v then self.wakes=self.wakes+1 end end
        return item
    end
    actor.Mesh=part(true,true)
    actor.cloth,actor.capsule,actor.optional=part(true,true),part(false,true),part(true,false)
    actor.optional.awake=false
    actor.K2_GetComponentsByClass=function(_,class)
        assert(class.name=="ActorComponent")
        return {actor.Mesh,actor.cloth,actor.capsule,actor.optional}
    end
    actor.tick=not asleep
    actor.IsActorTickEnabled=function(self) return self.tick end
    actor.SetActorTickEnabled=function(self,v) self.tick=v end
    actor.GetAttachedActors=function(_,out) out[1]=inHand end
    actor.bHidden=false
    return actor
end
local fan=castMember(true)
local tifa,aerith,offstage=castMember(true,fan),castMember(false),castMember(true)
offstage.bHidden=true
stage.GetAttachedActors=object({})
stage.GetAttachedActors=method(function(_,self,out)
    assert(self==stage)
    -- An effect can be destroyed while its attachment is still listed.
    local gone=setmetatable({IsValid=function() return false end},{__index=function() error("Read a destroyed actor") end})
    for i,actor in ipairs({gone,tifa,aerith,offstage}) do out[i]=actor end
end)
function FindObjects(class)
    if class=="EndCinemaSequenceActor" then return {object({GetWorld=getWorld,SequencePlayer=object({})}),stage} end
    if class=="EndModularCharacter" then return {extra} end
    return findSceneObjects(class)
end
pawn.bHidden=false
pawn.GetFullName=function() return "PC0004_00_Field_C /Game/Level/Game/EndGame" end
pawn.SetActorHiddenInGame=function(self,value) self.bHidden=value end
loader.FindActorFromWorld=method(function(_,_,key)
    if key==npc then return pawn end
    if key=="cut_prop" then return prop end
    if key=="cut_PC0004_00_rePoser_1" then return right end
    if key=="Other" then return left end
    return object({})
end)
costume="PC0004_00_Standard"
castSize=100
request(launch)
for i=1,20 do
    outstanding=0
    local state=request("status")
    assert(outstanding<=16)
    if state:find("playing") then break end
end
assert(player:IsPlaying() and registered and borrowed)
assert(#seaOffsets==2 and seaOffsets[2].X==630000 and seaOffsets[2].Y==-480000 and seaOffsets[2].Z==0)
assert(not sceneOcean.bHidden and fieldOcean.bHidden)
-- Playback which was never scrubbed does no extra work.
seek=nil; for i=1,12 do scrub() end
assert(not tifa.Mesh.awake and not tifa.tick)
assert(pawn.bHidden and spawnedName=="cut_PC0004_00_rePoser_1")
local rate=0.75
player.GetPlayRate=method(function() return rate end)
player.SetPlayRate=method(function(_,self,v) rate=v end)
castSize=3
player.frame=0
seek="42\t6.000"
scrub()
seek=nil
assert(player.frame==170 and rate*30<1)
for i=1,12 do scrub() end
assert(tifa.Mesh.awake and tifa.cloth.awake and tifa.tick)
assert(not tifa.capsule.awake and not tifa.optional.awake)
assert(aerith.Mesh.wakes==0 and not offstage.Mesh.awake and not offstage.tick)
request("seek 6")
assert(player.frame==110 and rate==1 and request("status"):find("paused"))
reevaluate()
assert(player:IsPlaying() and rate==1)
player.frame=171
reevaluate()
assert(player.frame==170 and player:IsPaused() and rate==0.75)
assert(prop.parent==stage and extra.Mesh.tick and extra.Mesh.bVisible)
assert(fan.Mesh.awake and fan.tick)
-- A lookalike actor in the same world belongs to a different sequence.
local foreignStage=object({GetWorld=getWorld,SequencePlayer=object({}),
    GetFullName=function() return "Actor World."..id end})
prop.parent=foreignStage
request("seek 4")
assert(prop.parent==foreignStage and prop.bHidden)
prop.parent=nil
request("seek 4")
assert(prop.parent==left and prop.socket=="Left" and not prop.bHidden)
request("seek 0")
assert(prop.parent==stage and prop.socket=="None" and prop.bHidden)
request("seek 2.6")
assert(prop.parent==right and prop.socket=="Right" and prop.bHidden)
request("seek 2")
assert(prop.parent==right and prop.socket=="Right" and not prop.bHidden)
assert(rate>0 and rate*30<1 and player:IsPlaying() and request("status"):find("paused"))
local stale=reevaluate
request("seek 1")
local count=jumps
stale()
assert(jumps==count and rate>0 and rate*30<1 and player.frame==20)
assert(prop.parent==right and prop.socket=="Right")
request("status")
player.frame=20
reevaluate()
assert(jumps==count+1 and player.frame==20 and player:IsPaused() and rate==0.75)
request("seek 2")
count=jumps
request("play")
reevaluate()
assert(jumps==count+1 and player:IsPlaying() and rate==0.75)
player.frame=51
scrub()
assert(prop.parent==right and not prop.bHidden)
-- A later shot can miss the event too.
offstage.bHidden=false
for i=1,12 do scrub() end
assert(offstage.Mesh.awake and offstage.cloth.awake and offstage.tick)
player.frame=65
scrub()
assert(prop.bHidden)
-- The game has already moved the prop at the handoff, but left it hidden.
prop.parent,prop.socket=left,"Left"
player.frame=80
scrub()
assert(prop.parent==left and not prop.bHidden)
player.frame=140
scrub()
assert(prop.parent==stage and prop.bHidden)
request("seek 1")
assert(rate>0 and rate*30<1)
assert(player.PlaybackSettings.bPauseAtEnd)
assert(menu.hidden and menu.mapHidden and markerOwner==id and scans==0)
assert(sun.bHidden and reflection.bHidden and not night.bHidden and hidden.bHidden)
assert(not fieldGrade.bEnabled and not disabledGrade.bEnabled and sceneGrade.bEnabled)
arrived=true
refresh()
assert(lateSun.bHidden)
assert(not foreign.bHidden)
streamed=true
refresh()
refresh()
assert(foreign.bHidden and not owned.bHidden)
player.frame=20
-- Release returns hidden actors to sleep. Anyone in view stays awake.
extra.bHidden=true
offstage.bHidden=true
request("end_studio")
assert(tifa.Mesh.awake and tifa.cloth.awake and tifa.tick)
assert(not offstage.Mesh.awake and not offstage.cloth.awake and not offstage.tick)
assert(#cameraResets==1 and cameraResets[1]==-11881)
assert(handoffs==1 and player.frame==-10)
assert(not extra.Mesh.tick and extra.Mesh.VisibilityBasedAnimTickOption==3 and extra.Mesh.bEnableUpdateRateOptimizations)
assert(rate==0.75)
reevaluate()
assert(rate==0.75 and player.frame==-10)
player.GetPlayRate,player.SetPlayRate=nil,nil
-- The game's loader shows a map's terrain. Props that shipped hidden stay hidden.
assert(not land.bHidden and tucked.bHidden and #direct==0)
assert(not shelf.bHidden and wall.bHidden, "Only invisible walls stay hidden in a room")
misplaced=nil
assert(not pawn.bHidden and hostLoaded and hostVisible)
gameplay.GetStreamingLevel=nil
FindObjects=baseFind
loader.FindActorFromWorld=previousLookup
costume=nil
assert(not foreign.bHidden)
assert(not menu.hidden and not menu.mapHidden and not borrowed and not markerOwner)
assert(not player.PlaybackSettings.bPauseAtEnd)
assert(not stagedCamera)
assert(not detachedBattle)
assert(not sun.bHidden and not reflection.bHidden and not night.bHidden and hidden.bHidden)
assert(not lateSun.bHidden and fieldGrade.bEnabled and not disabledGrade.bEnabled and sceneGrade.bEnabled)
assert(not next(streams) and not next(tables))
-- An interior can require maps outside the field's streaming list.
id="EV_GONGE_4110"
asset="/Game/Cut/Game/8500-GONGE/"..id.."/"..id.."."..id
local layers, visible, removed={}, false, 0
local room, other=skyActor("",true),skyActor("",true)
local roomLight=skyActor("",true)
local volume=object({GetWorld=getWorld,bEnabled=true,BlendWeight=1,Priority=0,Settings={ExposureBias=-7}})
function world:SpawnActor() error("Cutscene playback must not spawn a fill light") end
local previousFind=FindObjects
function FindObjects(name)
    if name=="PostProcessVolume" then return {volume} end
    if name=="StaticMeshActor" then return {room,other} end
    if name=="SpotLight" then return {roomLight} end
    return previousFind(name)
end
local dynamic=object({LoadLevelInstance=method(function(_,self,controller,name)
    assert(name:find("/Lighting/") or name:match("^/Game/.+_LaboratoryRoom_")
        or name:match("_ShinraMtgRoom_") or name:match("_EV5670Bar_") or name:match("2260%-CORLV_Light$")
        or name=="/Game/Level/Game/Field/1360-FERRY/Layout/1360-FERRY_Sea_Terrain_Strip")
    room.GetFullName=function() return "StaticMeshActor "..name.."_LevelInstance_12.Test" end
    if name:match("_Light$") then
        volume.GetFullName=function() return "PostProcessVolume "..name.."_LevelInstance_12.Test" end
        roomLight.GetFullName=function() return "SpotLight "..name.."_LevelInstance_12.Light" end
    end
    other.GetFullName=function() return "StaticMeshActor "..name..".Test" end
    local layer=object({
        IsLevelVisible=function() return visible end,
        SetShouldBeVisible=function(_,v) assert(not v) end,
        SetShouldBeLoaded=function(_,v) assert(not v) end,
        SetIsRequestingUnloadAndRemoval=method(function(_,self,v) assert(v); removed=removed+1 end),
    })
    table.insert(layers,layer)
    return layer
end)})
local lookup=FindObject
function FindObject(path)
    if path=="/Script/Engine.Default__LevelStreamingDynamic" then return dynamic end
    return lookup((path:gsub("8500%-GONGE","8400-GOLDE")))
end
local cinematic=CinematicRequest
function CinematicRequest(key,action,obj,region,ticket,alias)
    if action=="register" then assert(region=="8500-GONGE"); registered=true; tables[obj]=true; return 1 end
    return cinematic(key,action,obj,region,ticket,alias)
end
request("cutscene "..id.." start")
assert(request("status"):find("loading") and #layers==3 and not streams[id])
visible=true
assert(request("status"):find("playing") and reflection.bHidden)
assert(not room.bHidden and other.bHidden)
assert(not roomLight.bHidden)
roomLight.bHidden=true
refresh()
assert(roomLight.bHidden) -- Respect changes made after staging.
assert(not settings.bOverride_ExposureBias and settings.ExposureBias==0)
assert(volume.bEnabled)
player.frame=289
player:Pause()
request("end_studio")
assert(handoffs==1)
assert(not settings.bOverride_ExposureBias and settings.ExposureBias==0)
assert(volume.bEnabled)
assert(not reflection.bHidden and removed==3 and not detachedBattle and not next(streams))
-- A field entrance with a combat exit must stop without jumping to the end.
cameraMask=2
settings.bOverride_ExposureBias=true
settings.ExposureBias=-3
request("cutscene "..id.." start")
assert(request("status"):find("playing"))
player.frame=20
request("end_studio")
assert(handoffs==1 and removed==6 and not detachedBattle and not next(streams))
assert(settings.bOverride_ExposureBias and settings.ExposureBias==-3)
-- The reflection fallback must not bring back the field sun or override the lens.
do
    local oldFind, oldObject, oldRequest = FindObjects, FindObject, CinematicRequest
    function FindObject(path) return oldObject((path:gsub("8300%-CORLE","8500-GONGE"))) end
    function CinematicRequest(key,action,obj,region,ticket,alias)
        if action=="register" then assert(region=="8300-CORLE"); registered=true; tables[obj]=true; return 1 end
        return oldRequest(key,action,obj,region,ticket,alias)
    end
    cameraMask=4
    id="EV_CORLE_5122"
    asset="/Game/Cut/Game/8300-CORLE/"..id.."/"..id.."."..id
    request("cutscene "..id.." start")
    assert(request("status"):find("playing") and sun.bHidden and not reflection.bHidden)
    player.frame=20
    request("end_studio")
    assert(not stagedCamera and not sun.bHidden and not reflection.bHidden and handoffs==1)
    assert(settings.ExposureBias==-3 and not next(streams))
    -- An exact fixture match enables the lights between room props, never the
    -- rest of the village. A shared model at another position is insufficient.
    id="EV_CORLE_5670"
    asset="/Game/Cut/Game/8300-CORLE/"..id.."/"..id.."."..id
    local base="/Game/Level/Game/Field/"
    local parent=base.."2260-CORLV/Layout/2260-CORLV_Light"
    local cut=base.."3110-TEMPL/Layout/Cut/3110-TEMPL_EV5670Bar"
    local function item(path,x,light)
        local obj=skyActor("",false)
        obj.x=x
        obj.K2_GetActorLocation=function() return {X=obj.x,Y=0,Z=0} end
        obj.GetFullName=function()
            return (light and "PointLight " or "EndEnvironmentStaticMeshActor ")..path.."_LevelInstance_12.Test"
        end
        if light then obj.PointLightComponent=object({AttenuationRadius=50}) end
        return obj
    end
    local source=item(parent,100)
    local near,far=item(parent,300,true),item(parent,1000,true)
    function FindObjects(name)
        if name=="Actor" then return {source,item(cut.."_Light",100),item(cut.."_Terrain_Strip",500),near,far} end
        if name=="PointLight" then return {near,far} end
        return oldFind(name)
    end
    for _,x in ipairs({100,101}) do
        source.x=x
        request("cutscene "..id.." start")
        assert(request("status"):find("playing") and sun.bHidden and reflection.bHidden)
        assert(source.bHidden and far.bHidden and near.bHidden==(x~=100))
        request("end_studio")
        assert(not sun.bHidden and not reflection.bHidden and not next(streams))
    end
    FindObjects,FindObject,CinematicRequest=oldFind,oldObject,oldRequest
    cameraMask=2
end
-- Day and night sea scenes must preserve camera exposure.
settings.bOverride_ExposureBias=false
volume.GetFullName=function() return "PostProcessVolume /Game/Level/Game/Field/0001-WORLD/Layout/Lighting/Test" end
volume.bUnbound=true
volume.Settings.ExposureBias=-12.5
local fieldLookup=FindObject
function FindObject(path)
    return fieldLookup((path:gsub("8200%-JUNOE","8500-GONGE")))
end
local fieldRequest=CinematicRequest
function CinematicRequest(key,action,obj,region,ticket,alias)
    if action=="register" then assert(region=="8200-JUNOE"); registered=true; tables[obj]=true; return 1 end
    return fieldRequest(key,action,obj,region,ticket,alias)
end
local sea=terrain("1360-FERRY_Sea_Terrain")
local land=terrain("Foreign_Grass_Terrain")
local far=skyActor("",false)
far.GetFullName=function() return "EndEnvironmentStaticMeshActor /Game/Level/Game/Field/Test/Layout/FarLand/Foreign_Terrain_FarLand.Test" end
local originalHidden=skyActor("",true)
originalHidden.GetFullName=far.GetFullName
local function fieldMesh(region, suffix, class, folder)
    local actor=skyActor("",false)
    actor.GetFullName=function()
        return (class or "EndEnvironmentStaticMeshActor").." /Game/Level/Game/Field/"..region.."/"..(folder or "Layout").."/"..region..suffix..".Test"
    end
    return actor
end
local prop=fieldMesh("Mainland","_Gimmick")
local deck=fieldMesh("1360-FERRY","_Gimmick")
local collision=fieldMesh("Mainland","_GridPhys_1","BlockingVolume","GridPhys")
local cast=fieldMesh("Mainland","_Gimmick","Character")
local hidden=fieldMesh("Mainland","_Effect","EndNiagaraActor")
hidden.bHidden=true
local scenery={
    fieldMesh("Mainland","_Gimmick","P_Box_Physics_C"),
    fieldMesh("Mainland","_TimeSet_Morning","EndEnvironmentStaticMeshActor"),
    fieldMesh("Mainland","_GridPhys_1","P_Debris_Physics_C","GridPhys"),
    fieldMesh("Mainland","_Gimmick","BG1234_Flag_C"),
    fieldMesh("Mainland","_Gimmick","EndEnvironmentSkeletalMeshActor"),
    fieldMesh("Mainland","_Effect","EndNiagaraActor"),
}
local cameraX=200000
manager.GetCameraLocation=function() return {X=cameraX,Y=0,Z=0} end
local function resident(x)
    local actor=skyActor("",false)
    actor.GetFullName=function() return "MW1234_00_Citizen_C /Game/Level/Game/EndGame.EndGame:PersistentLevel.Test" end
    actor.K2_GetActorLocation=function() return {X=x,Y=0,Z=0} end
    return actor
end
local citizen,passenger=resident(100),resident(cameraX)
local prior, distantScans=FindObjects,0
local function beacon(class,visible)
    local owner=object({GetWorld=getWorld,GetFullName=function() return class.." /Game/Level/Game/EndGame.EndGame:PersistentLevel.Test" end})
    return object({
        Asset=object({GetFullName=function() return "NiagaraSystem /Game/Effect/Resident/Particle/Common/FX_R_Common_Tower_Loop_01" end}),
        GetOwner=function() return owner end, bVisible=visible,
        SetVisibility=function(self,v) self.bVisible=v end,
    })
end
local tower,off,authored=beacon("WorldSettings",true),beacon("WorldSettings",false),beacon("Actor",true)
terrainList={sea,land}
function FindObjects(name)
    if name=="NiagaraComponent" then return {tower,off,authored} end
    if name=="Actor" then
        distantScans=distantScans+1
        return {far,originalHidden,prop,deck,collision,cast,hidden,citizen,passenger,table.unpack(scenery)}
    end
    return prior(name)
end
for _,scene in ipairs({"EV_JUNOE_4015","EV_JUNOE_4601"}) do
    costume=scene=="EV_JUNOE_4015" and "PC0004_05_Soldier" or "PC0004_00_Standard"
    spawnedVariant=nil
    id=scene
    asset="/Game/Cut/Game/8200-JUNOE/"..id.."/"..id.."."..id
    request("cutscene "..id.." start")
    for i=1,10 do if request("status"):find("playing") then break end end
    assert(player:IsPlaying())
    local daylight=scene=="EV_JUNOE_4015"
    assert((spawnedVariant==costume)==daylight)
    if daylight then assert(spawnedName=="cut_PC0004_05_rePoser_1") end
    assert(not tower.bVisible and not off.bVisible and authored.bVisible)
    assert(land.bHidden==daylight and far.bHidden==daylight and not sea.bHidden)
    assert(prop.bHidden==daylight and not deck.bHidden and not collision.bHidden)
    assert(not cast.bHidden and hidden.bHidden)
    assert(citizen.bHidden==daylight and not passenger.bHidden)
    for _,actor in ipairs(scenery) do assert(actor.bHidden==daylight) end
    if daylight then
        far.bHidden=false
        local before=terrainScans
        for i=1,8 do refresh() end
        assert(far.bHidden and distantScans==1)
        cameraX=0
        refresh()
        assert(not citizen.bHidden and not passenger.bHidden)
        cameraX=200000
        refresh()
        assert(citizen.bHidden and not passenger.bHidden and distantScans==1)
        assert(terrainScans==before)
    end
    assert((streams["1360-FERRY_Sea_Terrain_Strip"]~=nil)~=daylight)
    assert(not settings.bOverride_ExposureBias and settings.ExposureBias==-3)
    request("end_studio")
    assert(not settings.bOverride_ExposureBias and settings.ExposureBias==-3)
    assert(not land.bHidden and not far.bHidden and not sea.bHidden and originalHidden.bHidden)
    assert(not prop.bHidden and hidden.bHidden and not citizen.bHidden)
    assert(tower.bVisible and not off.bVisible and authored.bVisible and not borrowed)
    for _,actor in ipairs(scenery) do assert(not actor.bHidden) end
end
-- Overlapping baked lights must register in the same order however the maps load: the
-- town's main light, the coast around it, then the areas inside it. In the hangar
-- boss fight the areas inside come before the coast.
for _,case in ipairs({{"EV_JUNOE_2530","Day","Office Coast City"},{"EV_JUNOE_8190","Sunset","Office City Coast"}}) do
    local time,expected=case[2],case[3]
    id=case[1]
    asset="/Game/Cut/Game/8200-JUNOE/"..id.."/"..id.."."..id
    local oldFind,oldObject,order=FindObjects,FindObject,{}
    local function baked(map, name, asleep)
        local actor=skyActor("",asleep or false)
        actor.GetFullName=function() return "PrecomputedLightEnvironmentActor /Game/Level/Game/Field/Test/Layout/"..map..".Test:PersistentLevel."..name end
        actor.SetActorHiddenInGame=function(self,v) self.bHidden=v; if not v then table.insert(order,name) end end
        return actor
    end
    local city=baked("1350-JNONT_City_TimeSet_"..time.."_LevelInstance_3","City")
    local coast=baked("1300-JUNOA_TimeSet_"..time,"Coast")
    local office=baked("1350-JNONT_TimeSet_"..time,"Office")
    local off=baked("1350-JNONT_Airport_TimeSet_"..time.."_LevelInstance_4","Off",true)
    local foreign=baked("1100-KALMT_TimeSet_Morning","Foreign")
    function FindObject(path) return oldObject((path:gsub("1350%-JNONT","8500-GONGE"))) end
    for _,loaded in ipairs({{city,coast,office,off,foreign},{foreign,coast,off,office,city}}) do
        function FindObjects(name)
            if name=="PrecomputedLightEnvironmentActor" then return loaded end
            return oldFind(name)
        end
        order,off.bHidden={},true
        request("cutscene "..id.." start")
        local state
        for i=1,60 do state=request("status"); if state:find("playing") then break end end
        assert(player:IsPlaying(),state)
        local last=table.concat(order," ")
        assert(last:match(expected.."$"),last)
        assert(not last:find("Foreign",1,true) and not office.bHidden and not foreign.bHidden)
        request("end_studio")
    end
    FindObjects,FindObject=oldFind,oldObject
end
-- Music follows the timeline. This scene starts its only track at frame 60.
do
    costume,castSize=nil,3
    cameraMask=4
    id="EV_MIDGR_6170"
    asset="/Game/Cut/Game/4000-MIDGR/"..id.."/"..id.."."..id
    local oldFind,oldObject,oldRequest,time0=FindObjects,FindObject,CinematicRequest,os.time
    local track=object({GetFullName=function() return "SQEXSEADMusic Midgr_109" end})
    local other=object({GetFullName=function() return "SQEXSEADMusic Kalm" end})
    local sound={Sound_=other,IsValid=function() return true end}
    local slot=object({BGM_=sound,GetFullName=function() return "SQEXSEADBGMSlot Test" end})
    local held,calls,layer,sounding,asked=0,{},"None",false,0
    local flags={}
    local story=object({IsStoryFlag=method(function(_,_,name) return flags[name] or false end)})
    local function note(name) return method(function(_,_,v) table.insert(calls,name..(v and "="..tostring(v) or "")) end) end
    local control=object({GetFullName=function() return "SQEXSEADBGMSlotController Test" end,
        IsPlaying=method(function() return sounding end),
        SetStopFadeOutTime=method(function() end),Stop=note("stop"),
        Set=method(function(_,_,v) assert(v==track); table.insert(calls,"set") end),
        SetSectionByName=note("section"),SetModeByName=note("mode"),
        SetSeekTime=method(function(_,_,v) table.insert(calls,string.format("seek=%.2f",v)) end),Play=note("play")})
    local statics=object({SuspendBGM_OptionalFade=method(function() held=held+1 end),
        ResumeBGM_OptionalFade=method(function() held=held-1; assert(held>=0) end)})
    local api=object({PlayBGM=method(function(_,_,index,name) assert(index==1); layer=name; asked=asked+1 end)})
    function FindObjects(name)
        if name=="SQEXSEADBGMSlot" then return {slot} end
        if name=="SQEXSEADBGMSlotController" then return {control} end
        return oldFind(name)
    end
    function FindObject(path)
        if path=="/Script/SQEXSEAD.Default__SQEXSEADStatics" then return statics end
        if path=="/Script/EndGame.Default__EndFieldAPI" then return api end
        if path=="/Script/EndDataBase.Default__EndDataBaseDataBaseAPI" then return story end
        if path=="/Game/Sound/BGM/bgm_Midgr_109.bgm_Midgr_109" then return track end
        return oldObject((path:gsub("4000%-MIDGR","8500-GONGE")))
    end
    function CinematicRequest(key,action,obj,region,ticket,alias)
        if action=="register" then assert(region=="4000-MIDGR"); registered=true; tables[obj]=true; return 1 end
        return oldRequest(key,action,obj,region,ticket,alias)
    end
    local function done(expected)
        assert(table.concat(calls," ")==expected,table.concat(calls," "))
        calls={}
    end
    player.GetEndTime=function() return time(5700) end
    seek=nil
    request("cutscene "..id.." start")
    for i=1,10 do if request("status"):find("playing") then break end end
    assert(player:IsPlaying() and held==0 and layer=="None")
    -- A plain pause holds and resumes in place.
    player.frame=100
    request("pause"); request("status")
    assert(held==1)
    request("play")
    assert(held==0); done("")
    -- After a seek, wait for the right track and then start it in step.
    request("seek 5"); reevaluate()
    assert(held==1 and layer=="bgm_Midgr_109")
    local target=player.frame
    request("play"); scrub()
    assert(held==1); done("")
    player.frame=target+3
    sound.Sound_=track
    scrub()
    assert(held==0); done(string.format("stop set seek=%.2f play",(target+3-60)*1001/30000))
    scrub(); request("status"); done("")
    -- Dragging holds the music once, however many positions arrive.
    for i=1,3 do seek="42\t"..(3+i)..".000"; scrub() end
    seek=nil
    assert(held==1)
    -- The loaded track needs no request until playback. A cue passed on the
    -- way can start it regardless, and must be stopped.
    local before=asked
    sounding=true
    request("seek 5"); reevaluate()
    sounding=false
    assert(held==1 and asked==before); done("stop")
    -- Playback skips 931-1097, or 1096-1308 instead if Aerith was the date.
    -- The music plays on, so later shots are that much earlier in it.
    local function aligned(seconds,skipped)
        request("seek "..seconds); reevaluate()
        local frame=player.frame
        calls={}
        request("play")
        assert(held==0); done(string.format("stop set seek=%.2f play",(frame-60-skipped)*1001/30000))
        return frame
    end
    assert(aligned(30,0)<931)
    local inside=aligned(34,0) -- A shot that playback would have skipped
    assert(inside>931 and inside<1097)
    assert(aligned(40,166)<1308)
    assert(aligned(46,166)>1308)
    flags.stfStory2350_GOLDS_ch12_datePartner_isAerith=true
    aligned(34,0); aligned(46,212)
    flags={}
    -- Before the first cue the field music plays.
    request("seek 1"); request("play")
    assert(held==0 and layer=="None"); done("")
    -- A track which never arrives must not leave the game silent.
    request("seek 5"); sound.Sound_=other
    request("play"); assert(held==1)
    os.time=function() return time0()+10 end
    scrub()
    os.time=time0
    assert(held==0); calls={}
    -- The held last frame is a pause too.
    player:Pause(); request("status"); assert(held==1)
    request("end_studio")
    assert(held==0 and layer=="None"); done("")
    -- A jump can skip the event that clears a fade. The overlay must match
    -- the timeline afterward, and a fade cut short must finish when resumed.
    do
        local overlay
        menu.IsFadeFilter=method(function(_,_,name) return name=="CutScene_FadeCtrl" and overlay~=nil end)
        menu.RemoveFadeFilter=method(function(_,_,name) assert(name=="CutScene_FadeCtrl"); overlay=nil end)
        menu.ChangeFadeFilter=method(function(_,_,name,color,seconds,destroy)
            assert(name=="CutScene_FadeCtrl" and overlay and color.R==color.G and color.G==color.B)
            overlay={shade=color.R,alpha=color.A,seconds=seconds,destroy=destroy}
        end)
        local stuck={shade=1,alpha=1}
        local function near(a,b) return math.abs(a-b)<0.01 end
        request("cutscene "..id.." start")
        for i=1,10 do if request("status"):find("playing") then break end end
        overlay=stuck
        request("status"); request("pause"); request("play")
        assert(overlay==stuck,"Playback without a jump must leave fades to the game")
        request("seek 5"); reevaluate()
        assert(overlay==nil,"A jump past a fade must clear the screen")
        overlay={shade=0,alpha=1}
        request("seek 1"); reevaluate()
        assert(overlay.shade==1 and overlay.alpha==1 and overlay.seconds==0)
        request("seek 2.17"); reevaluate()
        assert(player.frame==55 and overlay.shade==1 and near(overlay.alpha,0.5) and overlay.seconds==0)
        request("play")
        assert(overlay.alpha==0 and near(overlay.seconds,0.5) and overlay.destroy)
        request("seek 168.17"); reevaluate()
        assert(player.frame==5030 and overlay.shade==0 and near(overlay.alpha,0.5))
        request("play")
        assert(overlay.alpha==1 and near(overlay.seconds,1) and not overlay.destroy)
        request("seek 0"); reevaluate()
        assert(overlay==nil,"Nothing covers the screen before the first fade")
        request("seek 1"); reevaluate()
        assert(overlay==nil,"Only the game may create an overlay")
        -- The picture clears while dragging, before the shot settles.
        overlay=stuck; seek="42\t5.000"; scrub(); seek=nil
        assert(overlay==nil)
        reevaluate()
        -- The game applies the same event again while the picture settles.
        request("seek 5"); overlay=stuck; reevaluate()
        assert(overlay==nil)
        request("end_studio")
        menu.IsFadeFilter,menu.RemoveFadeFilter,menu.ChangeFadeFilter=nil,nil,nil
        calls={}
    end
    -- An error in the music player leaves playback alone and nothing held.
    request("cutscene "..id.." start")
    for i=1,10 do if request("status"):find("playing") then break end end
    request("seek 5"); sound.Sound_=track
    control.Set=method(function() error("music player") end)
    request("play")
    assert(player:IsPlaying() and held==0)
    request("end_studio")
    assert(held==0)
    -- Refuse a scene that would crash the game before it touches anything.
    assert(request("cutscene EV_GOLDE_6090 start","error"):find("chocobo race",1,true))
    -- Nothing may take over the field while a scene is still handing it back.
    request("cutscene "..id.." start")
    for i=1,10 do if request("status"):find("playing") then break end end
    local ask, delay, waiting = CinematicRequest, Delay, nil
    CinematicRequest=function(key,what,...)
        if what=="ended" then return 0 elseif what=="actor" then return 1 end
        return ask(key,what,...)
    end
    Delay=function(_,fn) waiting=fn end
    request("end_studio")
    assert(waiting)
    assert(request("cutscene "..id.." start","error"):find("still unloading",1,true))
    assert(request("cutscene current","error"):find("still unloading",1,true))
    assert(request("outfit /Game/Mesh.Mesh","error"):find("still unloading",1,true))
    -- A scene released as it starts can begin playing afterward. It must still stop.
    player:Play()
    waiting()
    assert(not player:IsPlaying())
    CinematicRequest, Delay = ask, delay
    waiting()
    request("cutscene "..id.." start")
    request("end_studio")
    -- A battle handoff drops the party's weapons and can carry off a member who
    -- was waiting elsewhere in town. Both must be back in place afterward.
    do
        local find=FindObjects
        local spot,at={X=9000,Y=0,Z=50},nil
        at=spot
        local friend=object({GetWorld=getWorld,GetAddress=function() return 501 end,bHidden=false,
            CharacterMovement=object({StopMovementImmediately=function() end}),
            GetFullName=function() return "Barret_C Town.Barret_C_1" end,
            K2_GetActorLocation=function() return at end,
            K2_GetActorRotation=function() return {Pitch=0,Yaw=0,Roll=0} end,
            K2_SetActorLocationAndRotation=function(_,to) at=to; return true end,
            SetActorHiddenInGame=function(self,v) self.bHidden=v end})
        local function mesh(path,owner)
            return object({SkeletalMesh=object({GetFullName=function() return "SkeletalMesh "..path end}),GetOwner=function() return owner end})
        end
        local attached={}
        local function weapon(holder,body,socket)
            local root={on=body,socket=socket}
            object(root)
            root.GetAttachParent=function() return root.on end
            root.GetAttachSocketName=function() return {ToString=function() return root.socket end} end
            local item=object({GetWorld=getWorld,bHidden=false,GetFullName=function() return "Weapon_C Town."..socket end,
                GetAttachParentActor=function() return root.on and holder end,K2_GetRootComponent=function() return root end,
                SetActorHiddenInGame=function(self,v) self.bHidden=v end,
                K2_AttachToComponent=function(_,to,name) root.on,root.socket=to,tostring(name); attached[socket]=(attached[socket] or 0)+1 end})
            return item,root
        end
        local cloudBody,friendBody=object({}),object({})
        local sword,swordRoot=weapon(pawn,cloudBody,"Back")
        local gun,gunRoot=weapon(friend,friendBody,"Arm")
        local stray,strayRoot=weapon(object({GetAddress=function() return 777 end}),object({}),"Guard")
        local template=object({GetWorld=function() return nil end})
        function FindObjects(name)
            if name=="SkeletalMeshComponent" then
                -- A weapon can be listed before its holder. Class templates are listed too.
                return {mesh("/Game/Character/Weapon/Sword",template),
                    mesh("/Game/Character/Weapon/Sword",sword),mesh("/Game/Character/Weapon/Gun",gun),
                    mesh("/Game/Character/Weapon/Rifle",stray),mesh("/Game/Character/Player/Barret",friend)}
            end
            return find(name)
        end
        local function start()
            request("cutscene "..id.." start")
            for i=1,10 do if request("status"):find("playing") then break end end
        end
        start()
        at={X=-70000,Y=100000,Z=-12000}; friend.bHidden=true
        swordRoot.on,gunRoot.on,strayRoot.on=nil,nil,nil
        sword.bHidden=true
        request("end_studio")
        assert(at==spot and not friend.bHidden,"A member waiting in town must return")
        assert(swordRoot.on==cloudBody and not sword.bHidden,"The sword must return to its holder")
        assert(gunRoot.on==friendBody and attached.Back==1 and attached.Arm==1)
        assert(not strayRoot.on,"Leave weapons outside the party alone")
        -- Leave a weapon the game returned itself, and a member who only shifted.
        start()
        local hand=object({}); swordRoot.on=hand; at={X=9040,Y=0,Z=50}
        request("end_studio")
        assert(swordRoot.on==hand and attached.Back==1 and at.X==9040)
        FindObjects=find
    end
    FindObjects,FindObject,CinematicRequest=oldFind,oldObject,oldRequest
end
print("Full cutscene bridge checks passed")

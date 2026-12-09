local UEHelpers = require("UEHelpers")
local preview
local previewClip
local previewOutfitPath
local previewWardrobes = {}
local previewPoseComponent
local studioFace
local snapshotPortraitHeight
local stagedPreview = false
local studioPlacement = "stage"
local previewElevation, previewGroundOffset, previewOffset = 0, 0, 0
local portraitStageAnchor
local previewNeedsStageAnchor = false
local previewGeneration = 0
local prefix = "[retroFITS portrait] "

local function valid(object)
    return object ~= nil and object:IsValid()
end
local loadObjectFromPackage

local function loadAsset(path, className, automatic)
    local class = StaticFindObject("/Script/Engine." .. className)
    assert(valid(class), "Engine class is unavailable: " .. className)
    print(prefix .. "Resolving " .. className .. " " .. path .. "\n")
    local asset = StaticFindObject(path)
    if not valid(asset) then
        -- Explicit loads can use the original Rebirth package resolver.
        -- Keep it out of automatic playback, where a cold load faulted.
        if automatic then
            error("Playback stopped before an unloaded shot. Scrub to that shot to load it, then resume.", 0)
        end
        asset = loadObjectFromPackage(path)
    end
    assert(valid(asset), "Asset could not be loaded: " .. path)
    assert(asset:IsA(class), "Expected " .. className .. ": " .. path)
    print(prefix .. "Resolved " .. asset:GetFullName() .. "\n")
    return asset
end

-- The Studio's post-physics callback runs on the game thread, but this UE4SS
-- build only permits its Lua LoadAsset helper inside loader-marked callbacks.
-- Use Unreal's reflected package loader for both stock and mounted assets.
loadObjectFromPackage = function(path)
    assert(path:match("^/[%w_./-]+$"), "Expected a game object path")
    local registry = StaticFindObject("/Script/AssetRegistry.Default__AssetRegistryHelpers")
    assert(valid(registry) and valid(registry.GetAsset), "Asset Registry helper unavailable")
    local packageName, objectName = path:match("^(.+)%.([^%.]+)$")
    assert(packageName and objectName, "Expected a full Unreal object path")
    local data
    if UnrealVersion.IsBelow(5, 1) then
        local objectPath
        if path:match("_%d+$") then
            -- Use Unreal's name conversion to preserve the numbered suffix on cooked meshes.
            local strings = StaticFindObject("/Script/Engine.Default__KismetStringLibrary")
            if valid(strings) and valid(strings.Conv_StringToName) then
                objectPath = strings:Conv_StringToName(path)
            end
        end
        data = {ObjectPath = objectPath or UEHelpers.FindOrAddFName(path)}
    else
        data = {PackageName = UEHelpers.FindOrAddFName(packageName),
            AssetName = UEHelpers.FindOrAddFName(objectName)}
    end
    return registry:GetAsset(data)
end

local function clearPreview(retire)
    previewGeneration = previewGeneration + 1
    local bodyActor = preview
    local faceActor = studioFace and studioFace.actor
    studioFace = nil
    preview = nil
    previewClip = nil
    previewOutfitPath = nil
    previewPoseComponent = nil
    snapshotPortraitHeight = nil
    stagedPreview = false
    previewOffset, previewNeedsStageAnchor = 0, false
    local function destroy()
        if valid(faceActor) then faceActor:K2_DestroyActor() end
        if valid(bodyActor) then bodyActor:K2_DestroyActor() end
    end
    if retire and valid(bodyActor) then
        bodyActor:SetActorHiddenInGame(true)
        bodyActor.SkeletalMeshComponent:SetComponentTickEnabled(false)
        if valid(faceActor) then faceActor.SkeletalMeshComponent:SetComponentTickEnabled(false) end
        -- Allow the last animation and Bonamik work to complete before unregistering
        -- the mesh, especially when the next preview uses a different outfit.
        ExecuteWithDelay(150, function() ExecuteInGameThread(destroy) end)
    else destroy() end
    print(prefix .. "Preview cleared\n")
end

local cloudStandardMesh = "/Game/Character/Player/PC0000_00_Cloud_Standard/Model/PC0000_00.PC0000_00"
local bloodOverlayNames = {[13] = "Cheek", [14] = "Palm", [15] = "BackOfHand", [25] = "Cheek2"}
local aerithBloodMesh = "/game/character/player/pc0003_18_aerith_noribbonblood/model/pc0003_18.pc0003_18"
local aerithNoRibbonMesh = "/Game/Character/Player/PC0003_10_Aerith_NoRibbon/Model/PC0003_10.PC0003_10"
local zackDirtyMesh = "/Game/Character/Player/PC0009_02_Zack_Dirty/Model/PC0009_02.PC0009_02"

local function isZackStandardOutfit(path)
    local folder = path:lower():match("^/game/character/player/(pc0009_%w+_zack_%w+)/model/")
    return folder == "pc0009_00_zack_standard" or folder == "pc0009_01_zack_aerithribbon"
end

local function isCloudBloodOverlay(path)
    return path:lower():match("^/game/character/player/pc0000_%d%d_cloud_cutbrood%w+/model/pc0000_%d%d%.pc0000_%d%d$") ~= nil
end

local function previewAppearance(path)
    if isCloudBloodOverlay(path) then path = cloudStandardMesh end
    if path:lower() == aerithBloodMesh then path = aerithNoRibbonMesh end
    local asset = StaticFindObject(path)
    local meshClass = StaticFindObject("/Script/Engine.SkeletalMesh")
    if valid(asset) and asset:IsA(meshClass) then return asset end
    local pathClass = path:sub(-2) == "_C" and path or path .. "_C"
    local generated = StaticFindObject(pathClass)
    if not valid(generated) and not valid(asset) then
        asset = loadObjectFromPackage(path)
        if valid(asset) and asset:IsA(meshClass) then return asset end
        generated = StaticFindObject(pathClass)
    end
    if not valid(generated) then generated = loadObjectFromPackage(pathClass) end
    local characterClass = StaticFindObject("/Script/EndGame.EndPlayerCharacter")
    assert(valid(generated) and generated:IsAnyClass() and valid(characterClass)
        and generated:IsChildOf(characterClass), "Asset is not a supported outfit mesh or character Blueprint: " .. path)
    local defaults = generated:GetCDO()
    local component = defaults.Mesh
    assert(valid(component) and valid(component.SkeletalMesh), "Outfit Blueprint has no skeletal mesh: " .. path)
    return component.SkeletalMesh, defaults.MaterialPack, component
end

local function copyPreviewMaterials(source, target)
    local materials = source.OverrideMaterials
    for slot = 1, #materials do
        local material = materials[slot]
        if valid(material) then target:SetMaterial(slot - 1, 0, material) end
    end
end

local beachBabesColors = {
    afteradark = "afterdark",
    afterdusk = "afterdusk",
    blackout = "blackout",
    passionfruit = "passionfruit",
    purple = "purple",
}

local gymMakeupMaterialSlots = {
    fannypack = "fannypack", hairclip = "hairclip", nike = "nike",
    NP0002_00_Hair = "NP0002_00_Hair", NP0070_01_Body = "NP0070_01_Body",
    NP0070_03_BodyA = "NP0070_03_BodyA", pant = "pant",
    PC0002_00_Hair = "PC0002_00_Hair", PC0002_00_Head = "PC0002_00_Head_v2",
    PC0002_00_Skin = "PC0002_00_Skin", PC0002_08_Hair = "PC0002_08_Hair",
    shirt = "shirt", visorband = "visorband", visorcap = "visorcap",
    walkman = "walkman", walkman_g = "walkman_g",
}

local function applyPreviewMaterialPack(component, pack)
    local fullName = pack:GetFullName()
    local root, slotMaterials, optionalSlots
    if fullName:lower() == "endmaterialpack /tifacostagymoutfit/metadata/makeup_materialpack.makeup_materialpack" then
        root, slotMaterials, optionalSlots = "/TifaCostaGymOutfit/Material/", gymMakeupMaterialSlots, true
    else
        local packName = fullName:match("^EndMaterialPack /BeachBabes/BP/.+%.([%w]+)_MP$")
        local color = packName and beachBabesColors[packName]
        assert(color, "This outfit's material pack is not supported by Portrait Studio yet")
        root = "/BeachBabes/Material/tifa_recolor/"
        slotMaterials = {
            t_swimsuit = "t_swimsuit_" .. color,
            t_swimsuit_filmic = "t_swimsuit_filmic_" .. (color == "blackout" and "afterdark" or color),
        }
    end
    local applied = 0
    for slot, name in pairs(slotMaterials) do
        local index = component:GetMaterialIndex(FName(slot))
        assert(index >= 0 or optionalSlots, "The outfit mesh has no material slot named " .. slot)
        if index >= 0 then
            local material = loadAsset(root .. name .. "." .. name, "MaterialInterface")
            component:SetMaterial(index, 0, material)
            applied = applied + 1
            print(prefix .. "Applied outfit material " .. name .. " to " .. slot .. "\n")
        end
    end
    assert(applied > 0, "The material pack has no matching slots on the outfit mesh")
end

local function applyZackDirt(component, shown)
    local materials = component.SkeletalMesh.Materials
    local function slotKey(material)
        return material.MaterialSlotName:ToString():lower():gsub("^pc0009_%d%d_", "")
    end
    local dirty = {}
    if shown then
        local source = loadAsset(zackDirtyMesh, "SkeletalMesh").Materials
        for i = 1, #source do
            local material = source[i]
            dirty[slotKey(material)] = material.MaterialInterface
        end
        local matched = 0
        for i = 1, #materials do
            if valid(dirty[slotKey(materials[i])]) then matched = matched + 1 end
        end
        assert(matched >= #source - 1 and matched > 0, "Zack's dirty materials do not match this outfit")
    end
    for i = 1, #materials do
        local slot = materials[i]
        local material = dirty[slotKey(slot)] or slot.MaterialInterface
        if valid(material) then component:SetMaterial(i - 1, 0, material) end
    end
end

local function applyWardrobe(component, path)
    if not valid(component) or not path then return {} end
    local failures = {}
    local options = previewWardrobes[path:lower()] or {}
    if options.zackDirty ~= nil then
        local ok, reason = pcall(applyZackDirt, component, options.zackDirty)
        if not ok then failures[#failures + 1] = tostring(reason) end
    end
    for _, option in ipairs(options) do
        local ok, reason = pcall(function()
            local slot = option.index or component:GetMaterialIndex(FName(option.slot))
            assert(slot >= 0 and slot < component:GetNumMaterials(), "Outfit material slot is unavailable")
            if option.value == "hidden" or option.value == "shown" then
                local lods = component:GetNumLODs()
                assert(lods > 0 and lods <= 16, "Outfit LOD count is unavailable")
                for lod = 0, lods - 1 do
                    component:ShowMaterialSection(slot, -1, option.value == "shown", lod)
                end
            else
                local material = option.material
                if not valid(material) then
                    material = loadAsset(option.value, "MaterialInterface")
                    option.material = material
                end
                component:SetMaterial(slot, 0, material)
            end
        end)
        if not ok then failures[#failures + 1] = tostring(reason) end
    end
    return failures
end

local function spawnPreview(args, staticPose, studio)
    assert(#args >= 3 and #args <= 6 and (#args < 6 or args[6] == "stage"),
        "Usage: rfportrait_pose <mesh object path> <AnimSequence object path> <seconds> [settle seconds] [roll degrees] [stage]")
    local seconds = tonumber(args[3])
    assert(seconds and seconds >= 0 and seconds < math.huge, "Time must be finite and nonnegative")
    local settle = #args == 3 and 2 or tonumber(args[4])
    assert(settle and settle >= 0 and settle <= 60, "Settle time must be between 0 and 60 seconds")
    local roll = #args < 5 and 0 or tonumber(args[5])
    assert(roll and roll >= -360 and roll <= 360, "Roll must be between -360 and 360 degrees")
    local controller = UEHelpers.GetPlayerController()
    assert(valid(controller), "Load a playable save first")
    local pawn = controller.Pawn
    local anchor = studio and valid(portraitStageAnchor) and portraitStageAnchor or pawn
    if not valid(anchor) and args[6] == "stage" then
        local manager = controller.PlayerCameraManager
        if valid(manager) then anchor = manager.ViewTarget.Target end
    end
    assert(valid(anchor), "No player pawn or cinematic camera available for preview placement")
    local world = anchor:GetWorld()
    assert(valid(world), "The player world is unavailable")

    local mesh, pack, defaults = previewAppearance(args[1])
    local animation
    if not staticPose then
        animation = loadAsset(args[2], "AnimSequence")
        assert(seconds <= animation.SequenceLength, "Time exceeds animation length")
        local skeleton = mesh.Skeleton
        local animationSkeleton = animation.Skeleton
        assert(valid(skeleton) and valid(animationSkeleton)
            and skeleton:GetFullName() == animationSkeleton:GetFullName(),
            "Mesh and animation must use the same skeleton")
    end

    local actorClass = StaticFindObject("/Script/Engine.SkeletalMeshActor")
    assert(valid(actorClass), "SkeletalMeshActor class is unavailable")
    local location = anchor:K2_GetActorLocation()
    local forward = anchor:GetActorForwardVector()
    local rotation = anchor:K2_GetActorRotation()
    local groundOffset = 0
    if studio and valid(pawn) then
        -- Character pawn origins can sit at the middle of the collision capsule.
        local ok, halfHeight = pcall(function()
            local capsule = pawn.CapsuleComponent
            if valid(capsule) and valid(capsule.GetScaledCapsuleHalfHeight) then
                return capsule:GetScaledCapsuleHalfHeight()
            end
        end)
        if ok and type(halfHeight) == "number" then groundOffset = -halfHeight end
    end
    local elevation = args[6] == "stage" and 12000 or 0
    if studio and studioPlacement == "world" then elevation = groundOffset end
    local actor = world:SpawnActor(actorClass, {
        X = location.X + forward.X * 250,
        Y = location.Y + forward.Y * 250,
        Z = location.Z + elevation +
            (math.abs(roll) % 360 == 180 and 200 or 0),
    }, { Pitch = 0, Yaw = rotation.Yaw + 180, Roll = roll })
    assert(valid(actor), "Could not spawn a preview actor")

    local component
    local ok, failure = pcall(function()
        actor:SetActorEnableCollision(false)
        component = actor.SkeletalMeshComponent
        assert(valid(component), "Preview actor has no skeletal mesh component")
        print(prefix .. "Assigning mesh to preview\n")
        component:SetSkeletalMesh(mesh, true)
        if defaults then copyPreviewMaterials(defaults, component) end
        if valid(pack) then applyPreviewMaterialPack(component, pack) end
        applyWardrobe(component, args[1])
        if args[6] == "stage" then
            -- UE4 uses 1 for mesh LOD 0 and 0 for automatic selection.
            component:SetForcedLOD(1)
            -- AlwaysTickPoseAndRefreshBones, including outside the gameplay view.
            component.VisibilityBasedAnimTickOption = 0
            component.bEnableUpdateRateOptimizations = false
            print(prefix .. "Stage requested mesh LOD 0 and off-camera bone refresh\n")
        end
        if staticPose then return end
        component:PlayAnimation(animation, false)
        component:SetPlayRate(0)
        component:SetPosition(seconds, false)
        assert(math.abs(component:GetPosition() - seconds) < 0.01, "Animation did not seek to the requested time")
        component:SetComponentTickEnabled(true)
        if valid(component.ResumeClothingSimulation) then
            component:ResumeClothingSimulation()
        else
            print(prefix .. "Clothing resume function unavailable on this build\n")
        end
    end)
    if not ok then
        actor:K2_DestroyActor()
        error(failure, 0)
    end
    clearPreview()
    preview = actor
    previewOutfitPath = args[1]
    previewClip = animation
    stagedPreview = args[6] == "stage"
    previewElevation, previewGroundOffset = elevation, groundOffset
    previewNeedsStageAnchor = studio == true
    if staticPose then return end
    print(prefix .. string.format("Preview posed at %.3f seconds\n", seconds))
    local generation = previewGeneration
    local function reportReady()
        if generation ~= previewGeneration or not valid(actor) or not valid(component) then return end
        local position = component:GetPosition()
        if math.abs(position - seconds) >= 0.01 then
            print(prefix .. string.format("Preview frame drifted to %.3f seconds\n", position))
            return
        end
        print(prefix .. string.format("Settle timer complete after %.2f seconds, frame held at %.3f\n",
            settle, position))
    end
    if settle == 0 then
        reportReady()
    else
        ExecuteWithDelay(math.floor(settle * 1000 + 0.5), function()
            ExecuteInGameThread(reportReady)
        end)
    end
end

local function listAssets(args)
    assert(#args == 1 and #args[1] >= 3, "Usage: rfportrait_assets <path fragment of at least 3 characters>")
    local fragment = args[1]:lower()
    local count = 0
    for _, className in ipairs({ "SkeletalMesh", "AnimSequence" }) do
        for _, asset in ipairs(FindAllOf(className) or {}) do
            if valid(asset) then
                local name = asset:GetFullName()
                if name:lower():find(fragment, 1, true) then
                    print(prefix .. name .. "\n")
                    count = count + 1
                end
            end
        end
    end
    print(prefix .. string.format("%d loaded assets matched\n", count))
end

local function capturePreview(args)
    assert(#args >= 1 and #args <= 4 and args[1]:match("^[%w_-]+$"), "Usage: rfportrait_capture <filename> [key|soft|ambient] [depth] [2048|4096]")
    local mode = args[2] or "rig"
    assert(mode == "key" or mode == "soft" or mode == "ambient" or mode == "rig", "Invalid lighting mode")
    local exportDepth = args[3] == "depth"
    assert(#args < 3 or exportDepth, "Expected depth as the third argument")
    local size = #args < 4 and 2048 or tonumber(args[4])
    assert(size == 2048 or size == 4096, "Expected a 2048 or 4096 pixel capture")
    assert(valid(preview), "Spawn the preview before capturing")
    local world = preview:GetWorld()
    local class = StaticFindObject("/Script/Engine.SceneCapture2D")
    local rendering = StaticFindObject("/Script/Engine.Default__KismetRenderingLibrary")
    assert(valid(class) and valid(rendering), "Scene capture classes are unavailable")
    local origin = preview:K2_GetActorLocation()
    local forward = preview:GetActorForwardVector()
    local yaw = preview:K2_GetActorRotation().Yaw + 180
    local height = origin.Z + (snapshotPortraitHeight or 140)
    local mesh = preview.SkeletalMeshComponent
    if valid(previewPoseComponent) then
        mesh = previewPoseComponent
        local function bone(name)
            return mesh:GetSocketTransform(FName(name), 0).Translation
        end
        local left, right, nose = bone("L_Eye"), bone("R_Eye"), bone("C_Nose_a")
        local dx = nose.X - (left.X + right.X) / 2
        local dy = nose.Y - (left.Y + right.Y) / 2
        local length = math.sqrt(dx * dx + dy * dy)
        assert(length > 0.1, "Facial landmarks did not resolve")
        forward = {X = dx / length, Y = dy / length}
        yaw = math.deg(math.atan(-dy, -dx))
        height = nose.Z - 38
    end
    print(prefix .. "Offscreen capture world: " .. world:GetFullName() .. "\n")
    local camera = world:SpawnActor(class, {
        X = origin.X + forward.X * 350,
        Y = origin.Y + forward.Y * 350,
        Z = height,
    }, { Pitch = 0, Yaw = yaw, Roll = 0 })
    assert(valid(camera), "Could not spawn the portrait camera")
    local lights = {}
    local function cleanup()
        for _, light in ipairs(lights) do
            if valid(light) then light:K2_DestroyActor() end
        end
        if valid(camera) then camera:K2_DestroyActor() end
    end
    local ok, failure = pcall(function()
        local capture = camera.CaptureComponent2D
        assert(valid(capture), "Scene capture component is unavailable")
        capture.bCaptureEveryFrame = false
        capture.bCaptureOnMovement = false
        capture.FOVAngle = 23
        -- UE4: PRM_UseShowOnlyList and SCS_FinalColorLDR.
        capture.PrimitiveRenderMode = 2
        capture.CaptureSource = 2
        capture:ShowOnlyComponent(mesh)
        if stagedPreview then
            capture.MaxViewDistanceOverride = 650
            local exposureOk, exposureError = pcall(function()
                local settings = capture.PostProcessSettings
                settings.bOverride_AutoExposureMinBrightness = true
                settings.bOverride_AutoExposureMaxBrightness = true
                settings.AutoExposureMinBrightness = 1.0
                settings.AutoExposureMaxBrightness = 1.0
                capture.PostProcessBlendWeight = 1.0
                assert(settings.bOverride_AutoExposureMinBrightness and settings.bOverride_AutoExposureMaxBrightness
                    and settings.AutoExposureMinBrightness == 1.0 and settings.AutoExposureMaxBrightness == 1.0,
                    "Exposure overrides did not read back")
            end)
            print(prefix .. (exposureOk and "Capture exposure limits set to 1.0" or tostring(exposureError)) .. "\n")
            local aaOk, aaError = pcall(function()
                assert(valid(capture.SetShowFlagSettings), "Capture show-flag setter unavailable")
                capture:SetShowFlagSettings({
                    { ShowFlagName = "AntiAliasing", Enabled = true },
                    { ShowFlagName = "TemporalAA", Enabled = true },
                })
            end)
            print(prefix .. (aaOk and "Requested capture TemporalAA show flag" or tostring(aaError)) .. "\n")
            local lightClass = StaticFindObject("/Script/Engine.PointLight")
            assert(valid(lightClass), "Portrait light class is unavailable")
            local right = {X = -forward.Y, Y = forward.X}
            local function light(front, side, height, intensity)
                local actor = world:SpawnActor(lightClass, {
                    X = origin.X + forward.X * front + right.X * side,
                    Y = origin.Y + forward.Y * front + right.Y * side,
                    Z = origin.Z + height,
                }, { Pitch = 0, Yaw = 0, Roll = 0 })
                assert(valid(actor), "Could not spawn a portrait light")
                lights[#lights + 1] = actor
                local component = actor.PointLightComponent
                if not valid(component) then component = actor.LightComponent end
                assert(valid(component), "Portrait light component is unavailable")
                component:SetMobility(2)
                component:SetAttenuationRadius(600)
                component:SetIntensity(intensity)
                component:SetCastShadows(false)
            end
            if mode == "key" then
                light(150, -80, 180, 24000)
            elseif mode == "soft" then
                light(175, -52, 175, 16000)
                light(190, 105, 145, 2400)
            elseif mode == "rig" then
                light(150, -110, 225, 650)
                light(130, 125, 145, 220)
                light(-115, 70, 205, 360)
            end
        end
        print(prefix .. string.format("Capture mode=%s source=%s\n",
            tostring(capture.PrimitiveRenderMode), tostring(capture.CaptureSource)))
        -- RTF_RGBA8 produces a PNG through ExportRenderTarget.
        local target = rendering:CreateRenderTarget2D(world, size, size, 2,
            { R = 0, G = 0, B = 0, A = 1 }, false)
        assert(valid(target), "Could not create the portrait render target")
        capture.TextureTarget = target
        local warmupMs = 300
        local accumulate = stagedPreview
        if accumulate then
            capture.bAlwaysPersistRenderingState = true
            capture.bCaptureEveryFrame = true
            warmupMs = 2000
            if valid(preview.PrestreamTextures) then
                preview:PrestreamTextures(8.0, true, 0)
                print(prefix .. "Requested portrait texture prestreaming\n")
            end
            print(prefix .. "Warming up portrait capture history for 2 seconds\n")
        end
        local captureGeneration = previewGeneration
        ExecuteWithDelay(warmupMs, function()
            ExecuteInGameThread(function()
                if captureGeneration ~= previewGeneration or not valid(camera) or not valid(target) then
                    cleanup()
                    return
                end
                local captured, reason = pcall(function()
                    if accumulate then
                        capture.bCaptureEveryFrame = false
                    else
                        capture:CaptureScene()
                    end
                end)
                if not captured then cleanup(); print(prefix .. tostring(reason) .. "\n"); return end
                ExecuteWithDelay(500, function()
                    ExecuteInGameThread(function()
                        local exported, errorMessage = pcall(function()
                            assert(valid(world) and valid(camera) and valid(target), "Capture expired before export")
                            rendering:ExportRenderTarget(world, target, ".", args[1] .. ".png")
                            if exportDepth then
                                local depth = rendering:CreateRenderTarget2D(world, size, size, 6,
                                    { R = 0, G = 0, B = 0, A = 1 }, false)
                                assert(valid(depth), "Could not allocate offscreen depth target")
                                capture.CaptureSource = 4 -- SceneDepth in R.
                                capture.TextureTarget = depth
                                capture:CaptureScene()
                                rendering:ExportRenderTarget(world, depth, ".", args[1] .. ".hdr")
                            end
                        end)
                        cleanup()
                        print(prefix .. (exported and "Export requested: " .. args[1] .. ".png" or tostring(errorMessage)) .. "\n")
                    end)
                end)
            end)
        end)
    end)
    if not ok then
        cleanup()
        error(failure, 0)
    end
end

local mainCaptureActive = false
local function defaultLights()
    return {
        key = {150, -80, 180, 24000, 1, 1, 1},
        fill = {175, 110, 150, 8000, 1, 1, 1},
        rim = {-115, 75, 205, 11000, 1, 1, 1},
    }
end
local portraitLights = defaultLights()
local portraitCubemap
local portraitCubemapIntensity
local portraitCubemapMode
local suppressReflectionEnvironment = false
local portraitEffect = "inherit"
local nightGrade = "off"
local nightLookup
local closeStudioCamera
local studioCamera
local function applyNightGrade(camera, mode, exposureBias)
    local settings = camera.CameraComponent.PostProcessSettings
    local useLookup = mode == "lut" or mode == "full"
    local useManual = mode == "exposure" or mode == "full"
    local useWhiteBalance = mode == "white" or mode == "full"
    if useLookup then
        assert(valid(nightLookup), "Gold Saucer night lookup table is not loaded")
        settings.ColorCorrectionLookUpTable = nightLookup
        assert(valid(settings.ColorCorrectionLookUpTable) and
            settings.ColorCorrectionLookUpTable:GetFullName() == nightLookup:GetFullName(),
            "Night color lookup table did not read back")
        print(prefix .. "Night color lookup applied: " .. nightLookup:GetFullName() .. "\n")
    end
    settings.bOverride_ColorCorrectionLookUpTable = useLookup
    settings.bOverride_AutoExposureMethod = useManual
    settings.bOverride_WhiteTemp = useWhiteBalance
    settings.bOverride_WhiteTint = useWhiteBalance
    settings.bOverride_VignetteIntensity = mode == "full"
    settings.bOverride_ExposureBias = mode == "full"
    if useManual then settings.AutoExposureMethod = 2 end
    if useWhiteBalance then
        settings.WhiteTemp = 6500
        settings.WhiteTint = 0
    end
    if mode == "full" then
        settings.VignetteIntensity = 0.333333
        exposureBias = exposureBias or -4
        settings.ExposureBias = exposureBias
        assert(math.abs(settings.ExposureBias - exposureBias) < .001 and settings.AutoExposureMethod == 2,
            "Gold Saucer exposure settings did not read back")
    end
    camera.CameraComponent.PostProcessBlendWeight = 1
    print(prefix .. "Night grade camera mode: " .. mode .. "\n")
end

local function captureMainView(args, holdView)
    local mode = args[4] or "key"
    assert(#args <= 6 and (mode == "rig" or mode == "ambient" or mode == "probe" or mode == "key" or mode == "soft")
        and (#args < 6 or args[6] == "transparent" or args[6] == "plate" or args[6] == "depth"),
        "Usage: rfportrait_main_capture [FOV] [warmup] [scale] [key|soft|rig|ambient|probe] [EV100] [transparent|plate|depth]")
    local transparent = args[6] == "transparent"
    local plate = args[6] == "plate"
    local depth = args[6] == "depth"
    local fov = #args == 0 and 25 or tonumber(args[1])
    local warmup = #args < 2 and 2 or tonumber(args[2])
    local scale = #args < 3 and 2 or tonumber(args[3])
    assert(scale == 1 or scale == 2 or scale == 4, "Capture scale must be 1, 2, or 4")
    assert(fov and fov >= 10 and fov <= 75, "FOV must be between 10 and 75 degrees")
    assert(warmup and warmup >= 0.25 and warmup <= 10, "Warmup must be between 0.25 and 10 seconds")
    local ev = #args >= 5 and tonumber(args[5]) or nil
    assert(#args < 5 or (ev and ev >= -10 and ev <= 20), "EV100 must be between -10 and 20")
    if stagedPreview and ev == nil then ev = 1 end
    assert(valid(preview), "Spawn a preview first")
    assert(not transparent or (scale == 2 and stagedPreview), "Transparent capture requires a staged preview at 2x")
    assert(not depth or (scale == 2 and stagedPreview), "Depth test requires a staged preview at 2x")
    assert(not mainCaptureActive, "A main-camera capture is already active")
    local controller = UEHelpers.GetPlayerController()
    assert(valid(controller), "Player controller unavailable")
    local manager = controller.PlayerCameraManager
    local original = valid(manager) and manager.ViewTarget.Target
    assert(valid(original), "Could not identify the original view target")
    local world = preview:GetWorld()
    local class = StaticFindObject("/Script/Engine.CameraActor")
    local system = StaticFindObject("/Script/Engine.Default__KismetSystemLibrary")
    assert(valid(class) and valid(system), "Main-camera capture classes unavailable")
    local origin = preview:K2_GetActorLocation()
    local forward = preview:GetActorForwardVector()
    local yaw = preview:K2_GetActorRotation().Yaw + 180
    local aim = {X = origin.X, Y = origin.Y, Z = origin.Z + 140}
    local distance = 350
    if holdView then
        aim.Z = origin.Z + 95
        distance = 500
    end
    if not holdView and valid(previewPoseComponent) then
        local function bone(name)
            return previewPoseComponent:GetSocketTransform(FName(name), 0).Translation
        end
        local left, right, nose = bone("L_Eye"), bone("R_Eye"), bone("C_Nose_a")
        local x, y = (left.X + right.X) / 2, (left.Y + right.Y) / 2
        local dx, dy = nose.X - x, nose.Y - y
        local length = math.sqrt(dx * dx + dy * dy)
        assert(length > 0.1, "Facial landmarks did not resolve")
        forward = {X = dx / length, Y = dy / length}
        yaw = math.deg(math.atan(-dy, -dx))
        aim = {X = x, Y = y, Z = (left.Z + right.Z) / 2 - 22}
        distance = 380
        if scale == 4 then
            aim = {X = origin.X, Y = origin.Y, Z = nose.Z - 38}
            distance = 350
        end
        if scale ~= 4 then origin = {X = x, Y = y, Z = aim.Z - 140} end
        print(prefix .. string.format("Framed from evaluated eye and nose landmarks (yaw %.1f)\n", yaw))
    end
    local camera = world:SpawnActor(class, {
        X = aim.X + forward.X * distance,
        Y = aim.Y + forward.Y * distance,
        Z = aim.Z,
    }, { Pitch = 0, Yaw = yaw, Roll = 0 })
    assert(valid(camera), "Could not spawn the main-view camera")
    local lights, lightRadii, manualLights = {}, {}, {}
    local maskComponent
    local originalMask
    local hiddenPreview
    local depthActor, depthTarget, depthRendering
    local originalReflectionEnvironment
    local originalEffects = {}
    local function restore()
        if closeStudioCamera == restore then
            local view = studioCamera
            closeStudioCamera = nil
            studioCamera = nil
            for _, field in ipairs({"restoreScreenshotUi", "restoreScreenshotQuality", "restoreCharacterCapture", "stopFrameTimer"}) do
                if view and view[field] then
                    local ok, failure = pcall(view[field])
                    if not ok or failure then
                        print(prefix .. "Studio cleanup " .. field .. ": " .. tostring(failure) .. "\n")
                    end
                end
            end
        end
        for _, entry in ipairs(originalEffects) do
            local object, property, value = table.unpack(entry)
            if valid(object) then
                local ok, failure = pcall(function()
                    if property == "bVisible" then object:SetVisibility(value, false)
                    else object[property] = value end
                    assert(object[property] == value, property .. " restoration failed")
                end)
                print(prefix .. (ok and ("Environment restored: " .. object:GetFullName()) or tostring(failure)) .. "\n")
            end
        end
        if originalReflectionEnvironment ~= nil and valid(world) and valid(controller) then
            local restored, failure = pcall(function()
                system:ExecuteConsoleCommand(world, "r.ReflectionEnvironment " ..
                    originalReflectionEnvironment, controller)
                assert(system:GetConsoleVariableIntValue("r.ReflectionEnvironment") ==
                    originalReflectionEnvironment, "Reflection environment restore did not read back")
            end)
            print(prefix .. (restored and "Reflection environment restored" or tostring(failure)) .. "\n")
        end
        if valid(depthActor) then depthActor:K2_DestroyActor() end
        if valid(hiddenPreview) then hiddenPreview:SetActorHiddenInGame(false) end
        if valid(maskComponent) then
            local restored, reason = pcall(function() maskComponent:SetRenderCustomDepth(originalMask) end)
            if not restored then print(prefix .. tostring(reason) .. "\n") end
        end
        if valid(controller) and valid(original) and valid(manager) and valid(camera) then
            local current = manager.ViewTarget.Target
            if valid(current) and current:GetFullName() == camera:GetFullName() then
                controller:SetViewTargetWithBlend(original, 0, 0, 0, false)
            end
        end
        for _, light in ipairs(lights) do
            if valid(light) then light:K2_DestroyActor() end
        end
        if valid(camera) then camera:K2_DestroyActor() end
        for _, light in ipairs(manualLights) do
            if valid(light) then light:K2_DestroyActor() end
        end
        mainCaptureActive = false
        print(prefix .. "Main-camera test finished\n")
    end
    local ok, failure = pcall(function()
        assert(valid(camera.CameraComponent), "Camera component unavailable")
        camera.CameraComponent.FieldOfView = fov
        if scale == 4 then
            camera.CameraComponent.AspectRatio = 1
            camera.CameraComponent.bConstrainAspectRatio = true
        end
        if ev ~= nil then
            local settings = camera.CameraComponent.PostProcessSettings
            settings.AutoExposureMinBrightness = ev
            settings.AutoExposureMaxBrightness = ev
            settings.bOverride_AutoExposureMinBrightness = true
            settings.bOverride_AutoExposureMaxBrightness = true
            camera.CameraComponent.PostProcessBlendWeight = 1
            assert(settings.bOverride_AutoExposureMinBrightness and settings.bOverride_AutoExposureMaxBrightness
                and math.abs(settings.AutoExposureMinBrightness - ev) < 0.01
                and math.abs(settings.AutoExposureMaxBrightness - ev) < 0.01, "Exposure settings did not read back")
            print(prefix .. string.format("Main-view exposure limits set to %.2f\n", ev))
        end
        if nightGrade ~= "off" then applyNightGrade(camera, nightGrade) end
        if portraitCubemap and portraitCubemapMode == "sphere" then
            assert(valid(portraitCubemap), "Selected portrait cubemap is no longer loaded")
            local reflectionClass = StaticFindObject("/Script/Engine.SphereReflectionCapture")
            assert(valid(reflectionClass), "SphereReflectionCapture class unavailable")
            local actor = world:SpawnActor(reflectionClass, origin, {Pitch = 0, Yaw = 0, Roll = 0})
            assert(valid(actor), "Could not spawn a sphere reflection capture")
            lights[#lights + 1] = actor
            local component = actor.CaptureComponent
            assert(valid(component), "Sphere reflection component unavailable")
            component.ReflectionSourceType = 1 -- Specified Cubemap
            component.Cubemap = portraitCubemap
            component.InfluenceRadius = 15000
            component.Brightness = portraitCubemapIntensity
            assert(component.ReflectionSourceType == 1 and valid(component.Cubemap)
                and math.abs(component.Brightness - portraitCubemapIntensity) < 0.01,
                "Sphere capture cubemap settings did not read back")
            if valid(component.SetCaptureIsDirty) then
                component:SetCaptureIsDirty()
                print(prefix .. "Sphere reflection capture refresh requested\n")
            else
                print(prefix .. "Sphere reflection capture refresh is unavailable in this build\n")
            end
            print(prefix .. string.format("Portrait sphere configured: %s brightness %.2f\n",
                component.Cubemap:GetFullName(), component.Brightness))
        elseif portraitCubemap and portraitCubemapMode == "sky" then
            assert(valid(portraitCubemap), "Selected portrait cubemap is no longer loaded")
            local skyClass = StaticFindObject("/Script/Engine.SkyLight")
            assert(valid(skyClass), "SkyLight class unavailable")
            local sky = world:SpawnActor(skyClass, origin, {Pitch = 0, Yaw = 0, Roll = 0})
            assert(valid(sky), "Could not spawn portrait skylight")
            lights[#lights + 1] = sky
            local component = sky.LightComponent
            if not valid(component) then component = sky.SkyLightComponent end
            assert(valid(component) and valid(component.SetCubemap), "Skylight cubemap setter unavailable")
            component:SetMobility(2)
            component.SourceType = 1 -- SLS_SpecifiedCubemap
            component:SetIntensity(portraitCubemapIntensity)
            component:SetCubemap(portraitCubemap)
            assert(component.SourceType == 1 and valid(component.Cubemap), "Skylight settings did not read back")
            if valid(component.RecaptureSky) then component:RecaptureSky() end
            print(prefix .. string.format("Portrait skylight applied: %s intensity %.2f\n",
                component.Cubemap:GetFullName(), portraitCubemapIntensity))
        elseif portraitCubemap then
            assert(valid(portraitCubemap), "Selected portrait cubemap is no longer loaded")
            local settings = camera.CameraComponent.PostProcessSettings
            settings.AmbientCubemap = portraitCubemap
            settings.bOverride_AmbientCubemapIntensity = true
            settings.AmbientCubemapIntensity = portraitCubemapIntensity
            camera.CameraComponent.PostProcessBlendWeight = 1
            assert(valid(settings.AmbientCubemap)
                and settings.AmbientCubemap:GetFullName() == portraitCubemap:GetFullName()
                and math.abs(settings.AmbientCubemapIntensity - portraitCubemapIntensity) < 0.01,
                "Cubemap settings did not read back")
            print(prefix .. string.format("Portrait cubemap applied: %s intensity %.2f\n",
                portraitCubemap:GetFullName(), portraitCubemapIntensity))
        end
        if mode ~= "ambient" then
            local lightClass = StaticFindObject("/Script/Engine.PointLight")
            assert(valid(lightClass), "Portrait light class is unavailable")
            local right = {X = -forward.Y, Y = forward.X}
            local probe = mode == "probe"
            local rig = {probe and {150, -80, 180, 30000, 1, 0, 0} or portraitLights.key}
            if mode == "soft" then
                rig[1] = {175, -52, 175, 16000, 1, 1, 1}
                rig[2] = {190, 105, 145, 2400, 1, 1, 1}
            elseif mode == "rig" then
                rig[2] = portraitLights.fill
                rig[3] = portraitLights.rim
            end
            for _, setting in ipairs(rig) do
                local front, side, height, intensity, r, g, b = table.unpack(setting)
                local light = world:SpawnActor(lightClass, {
                    X = origin.X + forward.X * front + right.X * side,
                    Y = origin.Y + forward.Y * front + right.Y * side,
                    Z = origin.Z + height,
                }, { Pitch = 0, Yaw = 0, Roll = 0 })
                assert(valid(light), "Could not spawn a portrait light")
                lights[#lights + 1] = light
                local component = light.PointLightComponent
                if not valid(component) then component = light.LightComponent end
                assert(valid(component), "Portrait light component unavailable")
                component:SetMobility(2) -- Movable
                lightRadii[#lights] = component.AttenuationRadius
                if mode == "soft" then component:SetAttenuationRadius(600) end
                component:SetIntensity(intensity)
                component:SetCastShadows(false)
                component:SetLightColor({ R = r, G = g, B = b, A = 1 }, false)
                if probe then
                    print(prefix .. string.format("Red light probe: mobility=%s intensity=%s radius=%s\n",
                        tostring(component.Mobility), tostring(component.Intensity),
                        tostring(component.AttenuationRadius)))
                end
            end
            print(prefix .. "Main-view lighting ready: " .. mode .. "\n")
        end
        if valid(preview.PrestreamTextures) then preview:PrestreamTextures(warmup + 6, true, 0) end
        assert(valid(system.ExecuteConsoleCommand), "Screenshot command is unavailable")
        if depth then
            local captureClass = StaticFindObject("/Script/Engine.SceneCapture2D")
            depthRendering = StaticFindObject("/Script/Engine.Default__KismetRenderingLibrary")
            assert(valid(captureClass) and valid(depthRendering), "Depth capture classes unavailable")
            depthActor = world:SpawnActor(captureClass, camera:K2_GetActorLocation(), camera:K2_GetActorRotation())
            assert(valid(depthActor), "Could not spawn the depth camera")
            local capture = depthActor.CaptureComponent2D
            assert(valid(capture), "Depth camera component unavailable")
            capture.bCaptureEveryFrame = false
            capture.bCaptureOnMovement = false
            capture.FOVAngle = fov
            if not valid(previewPoseComponent) then
                capture.PrimitiveRenderMode = 2
                capture:ShowOnlyComponent(preview.SkeletalMeshComponent)
            end
            capture.CaptureSource = 4 -- SceneDepth in R, in world units.
            -- Match the measured 2560x1440 viewport's 2x screenshot.
            -- Unreal's HDR exporter expects a half-float RGBA target.
            depthTarget = depthRendering:CreateRenderTarget2D(world, 5120, 2880, 6,
                { R = 0, G = 0, B = 0, A = 1 }, false)
            assert(valid(depthTarget), "Could not allocate a floating-point depth target")
            capture.TextureTarget = depthTarget
        end
        if transparent then
            system:ExecuteConsoleCommand(world, "r.CustomDepth", controller)
            local component = preview.SkeletalMeshComponent
            assert(valid(component) and valid(component.SetRenderCustomDepth)
                and type(component.bRenderCustomDepth) == "boolean", "Preview custom-depth control unavailable")
            originalMask = component.bRenderCustomDepth
            maskComponent = component
            component:SetRenderCustomDepth(true)
            assert(component.bRenderCustomDepth == true, "Preview custom-depth flag did not read back")
            print(prefix .. "Preview custom-depth flag enabled; queried renderer r.CustomDepth\n")
        elseif plate then
            hiddenPreview = preview
            hiddenPreview:SetActorHiddenInGame(true)
        end
        if suppressReflectionEnvironment then
            assert(valid(system.GetConsoleVariableIntValue), "Console variable reader unavailable")
            originalReflectionEnvironment = system:GetConsoleVariableIntValue("r.ReflectionEnvironment")
            assert(originalReflectionEnvironment > 0, "Reflection environment was already disabled")
            system:ExecuteConsoleCommand(world, "r.ReflectionEnvironment 0", controller)
            assert(system:GetConsoleVariableIntValue("r.ReflectionEnvironment") == 0,
                "Could not disable the reflection environment")
            print(prefix .. "Reflection environment disabled for the test frame\n")
        end
        if portraitEffect ~= "inherit" then
            local class = ({
                fog = "ExponentialHeightFogComponent",
                ambient = "SkyLightComponent",
                grading = "PostProcessVolume",
                night = "PostProcessVolume",
                localgrade = "PostProcessVolume",
            })[portraitEffect]
            local property = class == "PostProcessVolume" and "bEnabled" or "bVisible"
            for _, object in ipairs(FindAllOf(class) or {}) do
                if valid(object) and object[property] == true then
                    local name = object:GetFullName()
                    local night = name:find("GoldSky_Night", 1, true)
                    local localGrade = name:find("2350%-GOLDS")
                    if (night and portraitEffect ~= "localgrade") or (localGrade and portraitEffect ~= "night") then
                        originalEffects[#originalEffects + 1] = {object, property, true}
                        if property == "bVisible" then object:SetVisibility(false, false)
                        else object[property] = false end
                        assert(object[property] == false, property .. " disable did not read back")
                        print(prefix .. "Environment disabled: " .. name .. "\n")
                    end
                end
            end
            assert(#originalEffects > 0, "No enabled " .. class .. " found in the Gold Saucer levels")
        end
        mainCaptureActive = true
        controller:SetViewTargetWithBlend(camera, 0, 0, 0, false)
        if holdView then
            closeStudioCamera = restore
            studioCamera = {actor = camera, lights = lights, radii = lightRadii, manualLights = manualLights, heading = yaw - 180, orbit = 0}
            return
        end
        ExecuteWithDelay(math.floor(warmup * 1000 + 0.5), function()
            ExecuteInGameThread(function()
                local shotOk, reason = pcall(function()
                    local current = manager.ViewTarget.Target
                    assert(valid(camera) and valid(current) and current:GetFullName() == camera:GetFullName(),
                        "Game did not retain the test camera")
                    local command = transparent and "HighResShot 2 0 0 0 0 1"
                        or (scale == 4 and "HighResShot 4096x4096" or scale == 2 and "HighResShot 2" or "Shot")
                    system:ExecuteConsoleCommand(world, command, controller)
                    if depth then
                        depthActor.CaptureComponent2D:CaptureScene()
                        print(prefix .. "5120x2880 scene-depth pass requested\n")
                    end
                    print(prefix .. string.format("Main-camera screenshot requested at %.1f° FOV after %.2f seconds (%dx)\n",
                        fov, warmup, scale))
                end)
                if not shotOk then print(prefix .. tostring(reason) .. "\n") end
                ExecuteWithDelay(scale > 1 and 3500 or 600, function()
                    ExecuteInGameThread(function()
                        if shotOk and depth and valid(depthActor) and valid(depthTarget) then
                            local ok, message = pcall(function()
                                depthRendering:ExportRenderTarget(world, depthTarget, ".", "beachbabes-depth.hdr")
                            end)
                            print(prefix .. (ok and "Depth HDR export requested" or tostring(message)) .. "\n")
                        end
                        restore()
                    end)
                end)
            end)
        end)
    end)
    if not ok then restore(); error(failure, 0) end
end

local handlers = {}
local cameraTraceGeneration = 0

local function cameraTrace(args)
    cameraTraceGeneration = cameraTraceGeneration + 1
    if args[1] == "stop" then return end
    local seconds = tonumber(args[1]) or 90
    assert(seconds >= 1 and seconds <= 180, "Usage: rfportrait_camera_trace <1–180 seconds|stop>")
    local generation = cameraTraceGeneration
    local previous
    local remaining = math.ceil(seconds * 4)
    local function read(getter)
        local ok, value = pcall(getter)
        if ok and (type(value) == "number" or type(value) == "boolean" or type(value) == "string") then
            return tostring(value)
        end
        return "unavailable"
    end
    print(prefix .. "Camera trace started\n")
    LoopAsync(250, function()
        if generation ~= cameraTraceGeneration or remaining <= 0 then return true end
        remaining = remaining - 1
        ExecuteInGameThread(function()
            if generation ~= cameraTraceGeneration then return end
            local controller = UEHelpers.GetPlayerController()
            if not valid(controller) then return end
            local manager = controller.PlayerCameraManager
            if not valid(manager) then return end
            local target
            pcall(function() target = manager.ViewTarget.Target end)
            if not valid(target) then
                pcall(function() target = controller:GetViewTarget() end)
            end
            local fields = {
                "view=" .. read(function() return target:GetFullName() end),
                "fov=" .. read(function() return string.format("%.2f", manager.CameraCachePrivate.POV.FOV) end),
            }
            local function add(name, getter) fields[#fields + 1] = name .. "=" .. read(getter) end
            local pov
            pcall(function() pov = manager.CameraCachePrivate.POV end)
            if pov then
                add("viewPostProcessWeight", function() return pov.PostProcessBlendWeight end)
                for _, name in ipairs({"AutoExposureBias", "DepthOfFieldFstop", "DepthOfFieldFocalDistance",
                    "MotionBlurAmount", "ScreenPercentage", "AntiAliasingMethod"}) do
                    add("view" .. name, function() return pov.PostProcessSettings[name] end)
                    add("viewOverride" .. name, function() return pov.PostProcessSettings["bOverride_" .. name] end)
                end
            end
            local camera
            if valid(target) then pcall(function() camera = target.CameraComponent end) end
            if valid(camera) then
                add("camera", function() return camera:GetFullName() end)
                add("focalLength", function() return camera.CurrentFocalLength end)
                add("aperture", function() return camera.CurrentAperture end)
                add("focusDistance", function() return camera.CurrentFocusDistance end)
                add("postProcessWeight", function() return camera.PostProcessBlendWeight end)
                add("exposureBias", function() return camera.PostProcessSettings.AutoExposureBias end)
                add("exposureMin", function() return camera.PostProcessSettings.AutoExposureMinBrightness end)
                add("exposureMax", function() return camera.PostProcessSettings.AutoExposureMaxBrightness end)
            end
            local line = table.concat(fields, " | ")
            if line ~= previous then
                print(prefix .. "Camera trace " .. line .. "\n")
                previous = line
            end
        end)
        return false
    end)
end

local function register(name, handler)
    handlers[name] = function(args)
        local ok, failure = pcall(handler, args)
        if not ok then
            print(prefix .. tostring(failure) .. "\n")
        end
    end
    RegisterConsoleCommandHandler(name, function(_, args)
        handlers[name](args)
        return true
    end)
end

register("rfportrait_pose", spawnPreview)
local function controlPreviewClip(args, playRate, quiet)
    local action = args[1]
    assert((#args == 1 and (action == "play" or action == "pause" or action == "status"))
        or (#args == 2 and action == "seek"),
        "Usage: rfportrait_clip play|pause|status|seek <seconds>")
    assert(valid(preview) and valid(previewClip), "Spawn an animation preview first")
    local component = preview.SkeletalMeshComponent
    local clipLength = previewClip.SequenceLength
    if action == "seek" then
        local seconds = tonumber(args[2])
        assert(seconds and seconds >= 0 and seconds <= clipLength,
            "Seek time must be within the clip")
        component:SetPlayRate(0)
        component:SetPosition(seconds, false)
        if studioFace then
            studioFace.component:SetPlayRate(0)
            studioFace.component:SetPosition(math.min(seconds, studioFace.animation.SequenceLength), false)
        end
        assert(math.abs(component:GetPosition() - seconds) < 0.01, "Clip seek did not take effect")
    elseif action == "play" then
        local position = component:GetPosition()
        component:PlayAnimation(previewClip, false)
        component:SetPosition(position < clipLength and position or 0, false)
        component:SetPlayRate(playRate or 1)
        if studioFace then
            studioFace.component:PlayAnimation(studioFace.animation, false)
            studioFace.component:SetPosition(math.min(component:GetPosition(), studioFace.animation.SequenceLength), false)
            studioFace.component:SetPlayRate(playRate or 1)
        end
    elseif action == "pause" then
        component:SetPlayRate(0)
        if studioFace then studioFace.component:SetPlayRate(0) end
    end
    if not quiet then
        print(prefix .. string.format("Clip %s at %.3f / %.3f seconds\n",
            action, component:GetPosition(), clipLength))
    end
    return component:GetPosition(), clipLength
end
register("rfportrait_clip", controlPreviewClip)
local posePresets = {
    ["tifa-idle"] = {"/Game/Motion/Player/PC0002_Tifa/Event00/NT_Idle01_1.NT_Idle01_1", "0.25"},
    ["tifa-attack"] = {"/Game/Motion/Player/PC0002_Tifa/Battle00/B_NAttack01_0.B_NAttack01_0", "0.40"},
}
register("rfportrait_preset", function(args)
    if #args == 0 then
        print(prefix .. "Pose presets: tifa-idle, tifa-attack\n")
        return
    end
    local preset = posePresets[args[1]]
    assert(#args == 2 and preset, "Usage: rfportrait_preset <tifa-idle|tifa-attack> <mesh object path>")
    spawnPreview({args[2], preset[1], preset[2], "2", "0", "stage"})
end)
register("rfportrait_assets", listAssets)
register("rfportrait_clear", function() clearPreview() end)
local function getPreviewMaterial(component, slot)
    local overrides = component.OverrideMaterials
    if slot < #overrides and valid(overrides[slot + 1]) then
        return overrides[slot + 1]
    end
    local materials = component.SkeletalMesh.Materials
    if slot < #materials then return materials[slot + 1].MaterialInterface end
end

local function silhouetteMaterialSlots(mesh)
    local silhouette = {
        skin = true, head = true, face = true, mouth = true, teeth = true, tongue = true,
        hair = true, eye = true, eyes = true, iris = true, sclera = true, cornea = true,
        eyebrow = true, eyebrows = true, eyelash = true, eyelashes = true,
    }
    local apparel = {
        outfit = true, clothing = true, cloth = true, costume = true, armor = true,
        armour = true, gear = true, helmet = true, hat = true, headgear = true,
        accessory = true, accessories = true, jewelry = true, jewellery = true,
        earring = true, earrings = true, piercing = true, crown = true, glove = true, gloves = true,
        skirt = true, shirt = true, tops = true, pants = true, boots = true,
    }
    local slots = {}
    local count = mesh:GetNumMaterials()
    for slot = 0, count - 1 do
        local material = getPreviewMaterial(mesh, slot)
        if valid(material) then
            local name = material:GetFullName():match("%.([^%.]+)$") or ""
            local words = name:gsub("(%u)(%u%l)", "%1_%2"):gsub("(%l)(%u)", "%1_%2"):lower()
            local isSilhouette = false
            local isApparel = words:find("head_piece", 1, true) ~= nil
                or words:find("hair_clip", 1, true) ~= nil or words:find("hair_pin", 1, true) ~= nil
            for token in words:gmatch("[a-z]+") do
                isSilhouette = isSilhouette or silhouette[token] == true
                isApparel = isApparel or apparel[token] == true
            end
            if isSilhouette and not isApparel then slots[#slots + 1] = slot end
        end
    end
    assert(#slots > 0 and #slots < count, "Could not separate silhouette and clothing materials")
    print(prefix .. "Automatically selected silhouette slots: " .. table.concat(slots, ", ") .. "\n")
    return slots
end

do
    local overrides

    local function restore()
        if not overrides then return end
        for _, entry in ipairs(overrides) do
            if valid(entry.component) then
                entry.component:SetMaterial(entry.slot, 0, entry.original)
            end
        end
        overrides = nil
    end

    register("rfportrait_shop_material", function(args)
        local action = args[1]
        if action == "restore" then
            restore()
            return
        end
        assert(action == "list" or (action == "try" and #args >= 4 and #args % 2 == 0),
            "Usage: rfportrait_shop_material list|restore|try <unlit asset path> <component> <slot> [...]")
        assert(valid(preview), "Load a portrait preview first")
        local components = {body = preview.SkeletalMeshComponent, pose = previewPoseComponent}
        if studioFace and valid(studioFace.actor) then
            components.face = studioFace.actor.SkeletalMeshComponent
        end

        if action == "list" then
            for name, component in pairs(components) do
                if valid(component) then
                    for slot = 0, component:GetNumMaterials() - 1 do
                        local material = getPreviewMaterial(component, slot)
                        if valid(material) then
                            print(prefix .. string.format("Shop material %s %d %s\n",
                                name, slot, material:GetFullName()))
                        end
                    end
                end
            end
            return
        end

        restore()
        local replacement = loadAsset(args[2], "MaterialInterface")
        local originals = {}
        local slots = {}
        for i = 3, #args, 2 do
            local name, slot = args[i], tonumber(args[i + 1])
            local component = components[name]
            assert(valid(component), "Preview component unavailable: " .. name)
            assert(slot and slot % 1 == 0 and slot >= 0 and slot < component:GetNumMaterials(),
                "Invalid material slot for " .. name)
            local key = name .. ":" .. slot
            assert(not slots[key], "Duplicate slot: " .. key)
            slots[key] = true
            local original = getPreviewMaterial(component, slot)
            assert(valid(original), "Original material unavailable: " .. key)
            originals[#originals + 1] = {component = component, slot = slot, original = original}
        end

        overrides = originals
        local ok, failure = pcall(function()
            for _, entry in ipairs(originals) do
                entry.component:SetMaterial(entry.slot, 0, replacement)
            end
        end)
        if not ok then restore(); error(failure, 0) end
        ExecuteWithDelay(30000, function()
            ExecuteInGameThread(function()
                if overrides == originals then restore() end
            end)
        end)
        print(prefix .. "Shop material override active for 30 seconds\n")
    end)
end

register("rfportrait_capture", capturePreview)
register("rfportrait_main_capture", captureMainView)
register("rfportrait_environment", function(args)
    assert(#args == 0, "Usage: rfportrait_environment")
    local controller = UEHelpers.GetPlayerController()
    assert(valid(controller), "No player controller")
    local world = controller:GetWorld()
    assert(valid(world), "No active world")
    local anchor = valid(preview) and preview or controller.Pawn
    if not valid(anchor) and valid(controller.PlayerCameraManager) then
        anchor = controller.PlayerCameraManager.ViewTarget.Target
    end
    assert(valid(anchor), "No scene anchor")
    local origin = anchor:K2_GetActorLocation()

    local function read(object, key)
        local ok, value = pcall(function() return object[key] end)
        if ok then return value end
    end

    local function describe(value)
        if value == nil then return nil end
        if type(value) ~= "userdata" and type(value) ~= "table" then return tostring(value) end
        local ok, name = pcall(function()
            if value:IsValid() then return value:GetFullName() end
        end)
        if ok then return name end
        local keys = read(value, "R") ~= nil and {"R", "G", "B", "A"} or {"X", "Y", "Z", "W"}
        local values = {}
        for _, key in ipairs(keys) do
            local member = read(value, key)
            if type(member) == "number" then values[#values + 1] = string.format("%.4g", member) end
        end
        if #values > 0 then return "(" .. table.concat(values, ",") .. ")" end
    end

    local function properties(object, names)
        local values = {}
        for _, name in ipairs(names) do
            local value = describe(read(object, name))
            if value then values[#values + 1] = name .. "=" .. value end
        end
        return table.concat(values, " ")
    end

    local function inWorld(actor)
        if not valid(actor) then return false end
        local ok, ownerWorld = pcall(function() return actor:GetWorld() end)
        return ok and valid(ownerWorld) and ownerWorld:GetFullName() == world:GetFullName()
    end

    local function distance(actor)
        local at = actor:K2_GetActorLocation()
        local x, y, z = at.X - origin.X, at.Y - origin.Y, at.Z - origin.Z
        return math.sqrt(x * x + y * y + z * z)
    end

    print(prefix .. string.format("Environment world=%s anchor=%s location=(%.1f,%.1f,%.1f)\n",
        world:GetFullName(), anchor:GetFullName(), origin.X, origin.Y, origin.Z))
    local groups = {
        {"SkyLight", "LightComponent", {"Intensity", "LightColor", "SourceType", "Cubemap",
            "SourceCubemapAngle", "SkyDistanceThreshold", "IndirectLightingIntensity",
            "bRealTimeCapture", "bLowerHemisphereIsBlack", "LowerHemisphereColor"}},
        {"DirectionalLight", "LightComponent", {"Intensity", "LightColor", "Temperature",
            "bUseTemperature", "IndirectLightingIntensity", "VolumetricScatteringIntensity"}},
        {"PointLight", "LightComponent", {"Intensity", "LightColor", "AttenuationRadius"}},
        {"SpotLight", "LightComponent", {"Intensity", "LightColor", "AttenuationRadius"}},
        {"SphereReflectionCapture", "CaptureComponent", {"InfluenceRadius", "Brightness",
            "ReflectionSourceType", "Cubemap", "SourceCubemapAngle"}},
        {"BoxReflectionCapture", "CaptureComponent", {"BoxTransitionDistance", "Brightness",
            "ReflectionSourceType", "Cubemap", "SourceCubemapAngle"}},
        {"ExponentialHeightFog", "Component", {"FogDensity", "FogHeightFalloff",
            "FogInscatteringColor", "InscatteringColorCubemap", "FogCutoffDistance", "bEnableVolumetricFog"}},
        {"SkyAtmosphere", "SkyAtmosphereComponent", {"SkyLuminanceFactor",
            "RayleighScattering", "MieScattering"}},
        {"PostProcessVolume", "Settings", {"AmbientCubemap", "AmbientCubemapIntensity",
            "AmbientCubemapTint", "IndirectLightingColor", "IndirectLightingIntensity",
            "ColorSaturation", "ColorGamma", "ColorGain", "ColorOffset", "WhiteTemp", "WhiteTint",
            "AutoExposureBias", "AutoExposureMinBrightness", "AutoExposureMaxBrightness",
            "ScreenSpaceReflectionIntensity", "AmbientOcclusionIntensity", "VignetteIntensity"}},
    }
    for _, group in ipairs(groups) do
        local class, field, names = table.unpack(group)
        local matches = {}
        for _, actor in ipairs(FindAllOf(class) or {}) do
            if inWorld(actor) then
                matches[#matches + 1] = {actor, distance(actor)}
            end
        end
        table.sort(matches, function(a, b) return a[2] < b[2] end)
        print(prefix .. "Environment " .. class .. " count=" .. #matches .. "\n")
        for i = 1, math.min(#matches, 6) do
            local actor, centimeters = table.unpack(matches[i])
            local component = read(actor, field)
            if not component and field == "LightComponent" then
                component = read(actor, class .. "Component")
            end
            local details = component and properties(component, names) or ""
            if component and class == "PostProcessVolume" then
                local applied = {}
                for _, name in ipairs(names) do
                    if read(component, "bOverride_" .. name) then applied[#applied + 1] = name end
                end
                details = properties(actor, {"bEnabled", "bUnbound", "Priority", "BlendWeight", "BlendRadius"})
                    .. " overrides=" .. table.concat(applied, ",") .. " " .. details
            end
            print(prefix .. string.format("Environment %s %.0fcm %s %s\n",
                class, centimeters, actor:GetFullName(), details))
        end
    end
    for _, class in ipairs({"LevelStreaming", "Level", "SkyLightComponent",
        "DirectionalLightComponent", "PointLightComponent", "SpotLightComponent",
        "SphereReflectionCaptureComponent", "BoxReflectionCaptureComponent",
        "ExponentialHeightFogComponent", "SkyAtmosphereComponent",
        "PostProcessComponent", "PostProcessVolume"}) do
        local instances = FindAllOf(class) or {}
        print(prefix .. "Environment loaded " .. class .. " count=" .. #instances .. "\n")
        local samples = 0
        for _, object in ipairs(instances) do
            if valid(object) then
                print(prefix .. "Environment instance " .. object:GetFullName() .. " "
                    .. properties(object, {"Intensity", "LightColor", "SourceType", "Cubemap",
                        "Brightness", "FogDensity", "FogInscatteringColor", "bUnbound", "BlendWeight"}) .. "\n")
                samples = samples + 1
                if samples == 8 then break end
            end
        end
    end
    print(prefix .. "Environment GoldSky_Night details begin\n")
    for _, entry in ipairs({
        {"DirectionalLightComponent", {"Intensity", "Temperature", "bUseTemperature",
            "IndirectLightingIntensity", "VolumetricScatteringIntensity", "RelativeRotation",
            "LightColor", "bVisible", "Mobility"}},
        {"SphereReflectionCaptureComponent", {"InfluenceRadius", "Brightness", "ReflectionSourceType",
            "Cubemap", "SourceCubemapAngle", "CaptureOffset", "RelativeLocation", "bVisible"}},
        {"ExponentialHeightFogComponent", {"FogDensity", "FogHeightFalloff", "FogInscatteringColor",
            "InscatteringColorCubemap", "FogCutoffDistance", "bEnableVolumetricFog"}},
        {"PostProcessVolume", {"bEnabled", "bUnbound", "Priority", "BlendWeight", "BlendRadius"}},
    }) do
        local class, fields = table.unpack(entry)
        for _, object in ipairs(FindAllOf(class) or {}) do
            if valid(object) and object:GetFullName():find("GoldSky_Night", 1, true) then
                print(prefix .. "Environment GoldSky_Night " .. object:GetFullName() .. " " ..
                    properties(object, fields) .. "\n")
                local color = read(object, "LightColor")
                if color then
                    print(prefix .. "Environment GoldSky_Night light RGB " ..
                        properties(color, {"R", "G", "B"}) .. "\n")
                end
                local owner = class == "PostProcessVolume" and object
                    or (valid(object.GetOwner) and object:GetOwner() or nil)
                if valid(owner) then
                    local at = owner:K2_GetActorLocation()
                    local rotation = owner:K2_GetActorRotation()
                    print(prefix .. string.format(
                        "Environment GoldSky_Night owner=(%.1f,%.1f,%.1f) rotation=(%.2f,%.2f,%.2f)\n",
                        at.X, at.Y, at.Z, rotation.Pitch, rotation.Yaw, rotation.Roll))
                end
                if class == "PostProcessVolume" then
                    local settings = object.Settings
                    for _, key in ipairs({
                        "AmbientCubemap", "AmbientCubemapIntensity", "AmbientCubemapTint",
                        "IndirectLightingColor", "IndirectLightingIntensity", "ColorSaturation",
                        "ColorGamma", "ColorGain", "ColorOffset", "ColorSaturationShadows",
                        "ColorGammaShadows", "ColorGainShadows", "ColorOffsetShadows",
                        "ColorSaturationMidtones", "ColorGammaMidtones", "ColorGainMidtones",
                        "ColorOffsetMidtones", "ColorSaturationHighlights", "ColorGainHighlights",
                        "WhiteTemp", "WhiteTint", "SceneColorTint", "AutoExposureBias",
                        "AutoExposureMinBrightness", "AutoExposureMaxBrightness",
                        "ScreenSpaceReflectionIntensity", "AmbientOcclusionIntensity",
                        "BloomIntensity", "VignetteIntensity", "FilmSlope", "FilmToe", "FilmShoulder",
                    }) do
                        if read(settings, "bOverride_" .. key) then
                            local value = read(settings, key)
                            local detail = describe(value)
                            if type(value) == "userdata" or type(value) == "table" then
                                local channels = properties(value, {"R", "G", "B", "A", "X", "Y", "Z", "W"})
                                if channels ~= "" then detail = channels end
                            end
                            print(prefix .. "Environment GoldSky_Night override " .. key .. "=" ..
                                tostring(detail) .. "\n")
                        end
                    end
                end
            end
        end
    end
    for _, class in ipairs({"TextureCube", "StaticMeshComponent"}) do
        local count = 0
        for _, object in ipairs(FindAllOf(class) or {}) do
            if valid(object) then
                local name = object:GetFullName()
                if name:lower():find("goldsky", 1, true) then
                    print(prefix .. "Environment GoldSky_Night asset " .. name .. " " ..
                        properties(object, {"StaticMesh"}) .. "\n")
                    count = count + 1
                    if count == 15 then break end
                end
            end
        end
    end
    print(prefix .. "Environment scan finished\n")
end)
register("rfportrait_blank_map_probe", function(args)
    assert(#args <= 1, "Usage: rfportrait_blank_map_probe [world-object-path]")
    local path = args[1] or "/Game/RetroFitsPortrait/BlankPortrait.BlankPortrait"
    local map = StaticFindObject(path)
    if not valid(map) then map = LoadAsset(path) end
    assert(valid(map), "Could not load capture map " .. path)
    print(prefix .. "Capture map resolved: " .. map:GetFullName() .. "\n")
end)
local portraitNightLevel
register("rfportrait_night_level", function(args)
    if #args == 1 and args[1] == "release" then
        portraitCubemap = nil
        portraitCubemapIntensity = nil
        if valid(portraitNightLevel) then
            portraitNightLevel:SetShouldBeVisible(false)
            portraitNightLevel:SetShouldBeLoaded(false)
            if valid(portraitNightLevel.SetIsRequestingUnloadAndRemoval) then
                portraitNightLevel:SetIsRequestingUnloadAndRemoval(true)
            end
        end
        portraitNightLevel = nil
        print(prefix .. "Night level release requested\n")
        return
    end
    assert(#args == 0, "Usage: rfportrait_night_level [release]")
    assert(not valid(portraitNightLevel), "Night level already requested")
    local controller = UEHelpers.GetPlayerController()
    assert(valid(controller), "No title-screen controller")
    local path = "/Game/Level/Game/Field/0001-WORLD/Layout/Lighting/Mount/0001-WORLD_GoldSky_Night"
    local gameplay = StaticFindObject("/Script/Engine.Default__GameplayStatics")
    assert(valid(gameplay) and valid(gameplay.GetStreamingLevel), "GetStreamingLevel unavailable")
    local level = gameplay:GetStreamingLevel(controller, FName(path))
    assert(valid(level), "Gold Saucer night level is not registered in the current world")
    level:SetShouldBeVisible(false)
    level:SetShouldBeLoaded(true)
    portraitNightLevel = level
    level:SetShouldBeVisible(false)
    print(prefix .. "Night level load requested without adding it to the visible scene\n")
end)
local function loadNightLookup()
    if valid(nightLookup) then return end
    local stockPath = "/Game/Lighting/LUT/1000-EASTC/1000-EASTC_night_HDR.1000-EASTC_night_HDR"
    local loaded, asset = pcall(loadAsset, stockPath, "VolumeTexture")
    nightLookup = loaded and asset
        or loadAsset("/RetroFITSNightGrade/GoldSaucerNight.GoldSaucerNight", "VolumeTexture")
end

register("rfportrait_night_grade", function(args)
    local mode = args[1]
    assert(#args == 1 and (mode == "off" or mode == "exposure" or mode == "white" or mode == "lut" or mode == "full"),
        "Usage: rfportrait_night_grade off|exposure|white|lut|full")
    if mode == "lut" or mode == "full" then loadNightLookup() end
    nightGrade = mode
    print(prefix .. "Night grade selected: " .. mode .. "\n")
end)
register("rfportrait_night_grade_dump", function(args)
    assert(#args == 0, "Usage: rfportrait_night_grade_dump")
    local volume
    for _, item in ipairs(FindAllOf("PostProcessVolume") or {}) do
        if valid(item) and item:GetFullName():find("GoldSky_Night_PostEV4", 1, true) then volume = item; break end
    end
    assert(valid(volume), "Gold Saucer night post-process volume is unavailable")
    local settings = volume.Settings
    local fields = {"ColorGradingLUT", "ColorGradingIntensity", "ColorCorrectionShadowsMax",
        "ColorCorrectionHighlightsMin", "ColorCorrectionHighlightsMax", "SceneColorTint",
        "FilmWhitePoint", "FilmSaturation", "FilmContrast", "FilmDynamicRange",
        "FilmHealAmount", "FilmToeAmount", "FilmShadowTint", "FilmShadowTintBlend",
        "FilmShadowTintAmount", "WhiteTemp", "WhiteTint", "VignetteIntensity",
        "AutoExposureMethod", "AutoExposureBiasCurve", "AutoExposureMeterMask",
        "AmbientCubemap", "AmbientCubemapIntensity", "AmbientCubemapTint",
        "IndirectLightingColor", "IndirectLightingIntensity", "BlueCorrection",
        "ExpandGamut", "ToneCurveAmount", "WeightedBlendables"}
    local struct = StaticFindObject("/Script/Engine.PostProcessSettings")
    if valid(struct) then
        local ok, message = pcall(function()
            struct:ForEachProperty(function(property)
                local name = property:GetFName():ToString():match("^bOverride_(.+)$")
                if name and settings["bOverride_" .. name] == true then
                    fields[#fields + 1] = name
                end
            end)
        end)
        print(prefix .. "Night grade reflection enumeration: " .. (ok and "ok" or tostring(message)) .. "\n")
    end
    local seen = {}
    for _, name in ipairs(fields) do
        local ok, value, override = pcall(function()
            return settings[name], settings["bOverride_" .. name]
        end)
        if ok and value ~= nil and not seen[name] then
            seen[name] = true
            local named, fullName = pcall(function()
                if value:IsValid() then return value:GetFullName() end
            end)
            if named and fullName then value = fullName end
            print(prefix .. "Night grade " .. name .. "=" .. tostring(value)
                .. " override=" .. tostring(override) .. "\n")
        end
    end
    local ok, count = pcall(function() return settings.WeightedBlendables.Array:GetArrayNum() end)
    if ok then
        print(prefix .. "Night grade blendable count=" .. count .. "\n")
        for index = 1, math.min(count, 32) do
            local entry = settings.WeightedBlendables.Array[index]
            if valid(entry.Object) then
                print(prefix .. "Night grade blendable " .. entry.Object:GetFullName() ..
                    " weight=" .. tostring(entry.Weight) .. "\n")
            end
        end
    end
end)
register("rfportrait_environment_test", function(args)
    local mode = args[1]
    assert(#args == 1 and (mode == "inherit" or mode == "fog" or mode == "ambient" or mode == "grading" or mode == "night" or mode == "localgrade"),
        "Usage: rfportrait_environment_test inherit|fog|ambient|grading|night|localgrade")
    portraitEffect = mode
    print(prefix .. "Next capture environment mode: " .. args[1] .. "\n")
end)
register("rfportrait_reflection_test", function(args)
    assert(#args == 1 and (args[1] == "off" or args[1] == "inherit"),
        "Usage: rfportrait_reflection_test <off|inherit>")
    suppressReflectionEnvironment = args[1] == "off"
    print(prefix .. "Next capture reflection environment mode: " .. args[1] .. "\n")
end)
register("rfportrait_cubemap", function(args)
    if #args == 1 and args[1] == "off" then
        portraitCubemap = nil
        portraitCubemapIntensity = nil
        print(prefix .. "Portrait cubemap cleared\n")
        return
    end
    local intensity = tonumber(args[2])
    assert((#args == 2 or (#args == 3 and (args[3] == "sky" or args[3] == "sphere"))) and intensity and intensity > 0 and intensity <= 10,
        "Usage: rfportrait_cubemap <standalone|goldsky|reflection> <intensity> [sky|sphere] | off")
    if args[1] == "standalone" then
        local path = "/RetroFITSGoldSkyCapture/GoldSkyReflection.GoldSkyReflection"
        portraitCubemap = loadAsset(path, "TextureCube")
        portraitCubemapIntensity = intensity
        portraitCubemapMode = args[3]
        print(prefix .. "Standalone portrait cubemap selected for the next capture\n")
        return
    end
    local suffixes = {
        goldsky = "DistantView_F4D89DF44C791DF1145C85B52CAB06CF",
        reflection = "NewReflectionComponentTextureCompressedHDR6A5250F6437093042BDEE89F8CCF6032",
    }
    assert(suffixes[args[1]], "Unknown cubemap preset")
    local base = "/Game/Level/Game/Field/0001-WORLD/Layout/Lighting/Mount/0001-WORLD_GoldSky_Night_BuiltData.0001-WORLD_GoldSky_Night_BuiltData"
    local cube
    for _, item in ipairs(FindAllOf("TextureCube") or {}) do
        if valid(item) and item:GetFullName():find(suffixes[args[1]], 1, true) then
            cube = item
            break
        end
    end
    if not valid(cube) then cube = loadAsset(base .. ":" .. suffixes[args[1]], "TextureCube") end
    portraitCubemap = cube
    portraitCubemapIntensity = intensity
    portraitCubemapMode = args[3]
    print(prefix .. "Portrait cubemap selected for the next capture\n")
end)
register("rfportrait_light", function(args)
    if #args == 1 and args[1] == "reset" then
        portraitLights = defaultLights()
        print(prefix .. "Lighting presets reset\n")
        return
    end
    local name = args[1]
    assert(#args == 8 and portraitLights[name],
        "Usage: rfportrait_light <key|fill|rim> <front> <side> <height> <intensity> <r> <g> <b> | reset")
    local values = {}
    for i = 1, 7 do
        local value = tonumber(args[i + 1])
        local lo, hi = -2000, 2000
        if i == 4 then lo, hi = 0, 100000 end
        if i > 4 then lo, hi = 0, 1 end
        assert(value and value >= lo and value <= hi, "Invalid light setting at argument " .. (i + 1))
        values[i] = value
    end
    portraitLights[name] = values
    print(prefix .. "Updated " .. name .. " for the next capture\n")
end)
register("rfportrait_camera_trace", cameraTrace)

local cutsceneSwap
register("rfportrait_cutscene_meshes", function(args)
    assert(#args == 0, "Usage: rfportrait_cutscene_meshes")
    for _, component in ipairs(FindAllOf("SkeletalMeshComponent") or {}) do
        if valid(component) and valid(component.SkeletalMesh) then
            local mesh = component.SkeletalMesh:GetFullName()
            if mesh:lower():find("pc0002", 1, true) then
                local owner = component:GetOwner()
                print(prefix .. "Tifa component=" .. component:GetFullName() .. " | mesh=" .. mesh
                    .. " | owner=" .. (valid(owner) and owner:GetFullName() or "unavailable") .. "\n")
            end
        end
    end
    print(prefix .. "Tifa component scan complete\n")
end)

register("rfportrait_cutscene_swap", function(args)
    assert(#args == 2, "Usage: rfportrait_cutscene_swap <component object path> <mesh object path>")
    assert(not cutsceneSwap or not valid(cutsceneSwap.component), "Restore the previous swap first")
    local component
    for _, candidate in ipairs(FindAllOf("SkeletalMeshComponent") or {}) do
        if valid(candidate) and candidate:GetFullName():match("^%S+ (.+)$") == args[1] then
            component = candidate
            break
        end
    end
    assert(valid(component), "Target must match a live skeletal mesh component")
    local original = component.SkeletalMesh
    assert(valid(original) and original:GetFullName():lower():find("pc0002", 1, true),
        "Target must be a stock Tifa component")
    local replacement = loadAsset(args[2], "SkeletalMesh")
    assert(valid(original.Skeleton) and valid(replacement.Skeleton)
        and original.Skeleton:GetFullName() == replacement.Skeleton:GetFullName(),
        "The replacement must use the same skeleton")
    cutsceneSwap = { component = component, original = original }
    component:SetSkeletalMesh(replacement, false)
    print(prefix .. "Cutscene mesh assigned: " .. component.SkeletalMesh:GetFullName() .. "\n")
end)

register("rfportrait_cutscene_restore", function(args)
    assert(#args == 0, "Usage: rfportrait_cutscene_restore")
    if cutsceneSwap and valid(cutsceneSwap.component) and valid(cutsceneSwap.original) then
        cutsceneSwap.component:SetSkeletalMesh(cutsceneSwap.original, false)
        print(prefix .. "Cutscene mesh restored: " .. cutsceneSwap.original:GetFullName() .. "\n")
    end
    cutsceneSwap = nil
end)

-- Local test control for builds where the Unreal console does not open.
local commandPath = debug.getinfo(1, "S").source:match("^@(.+)[/\\][^/\\]+$")
if commandPath then
    local snapshotPath = commandPath .. "/tifa-cutscene-bones.tsv"
    local function readPose(posePath)
        local rows = {}
        local file = assert(io.open(posePath or snapshotPath, "r"))
        local header = file:read("*l")
        if header ~= "bone\tx\ty\tz\tqx\tqy\tqz\tqw\tsx\tsy\tsz" then
            file:close()
            error("This is not a retroFITS pose file")
        end
        local invalid
        for line in file:lines() do
            local fields = {}
            for field in line:gmatch("[^\t]+") do fields[#fields + 1] = field end
            if #fields ~= 11 or #rows >= 4096 then invalid = true; break end
            for i = 2, 11 do
                local number = tonumber(fields[i])
                if not number or number ~= number or math.abs(number) >= math.huge then
                    invalid = true
                    break
                end
            end
            if invalid then break end
            rows[#rows + 1] = fields
        end
        file:close()
        assert(not invalid, "Pose contains invalid bone data")
        assert(#rows > 0, "Snapshot contains no bones")
        return rows
    end

    local function setPose(component, rows)
        local applied = 0
        for _, row in ipairs(rows) do
            local name = FName(row[1])
            if component:GetBoneIndex(name) >= 0 then
                component:SetBoneTransformByName(name, {
                    Translation = {X = tonumber(row[2]), Y = tonumber(row[3]), Z = tonumber(row[4])},
                    Rotation = {X = tonumber(row[5]), Y = tonumber(row[6]), Z = tonumber(row[7]), W = tonumber(row[8])},
                    Scale3D = {X = tonumber(row[9]), Y = tonumber(row[10]), Z = tonumber(row[11])},
                }, 1) -- EBoneSpaces::ComponentSpace
                applied = applied + 1
                if row[1] == "C_Head_a" then snapshotPortraitHeight = tonumber(row[4]) - 12 end
            end
        end
        assert(applied > 0, "No snapshot bones matched the outfit")
        return applied
    end

    local function applySnapshot(args, posePath, idlePath, staticPose, studio)
        assert(#args <= 1, "Usage: rfportrait_apply_snapshot [Tifa mesh path]")
        local meshPath = args[1] or "/BeachBabes/MetaData/tifa_beachbabe.tifa_beachbabe"
        local rows = readPose(posePath)
        local poseClass = StaticFindObject("/Script/Engine.PoseableMeshComponent")
        assert(valid(poseClass), "PoseableMeshComponent class unavailable")
        spawnPreview({meshPath,
            idlePath or "/Game/Motion/Player/PC0002_Tifa/Event00/NT_Idle01_1.NT_Idle01_1", "0.25", "0", "0", "stage"}, staticPose, studio)
        local ok, failure = pcall(function()
            assert(valid(preview.AddComponentByClass), "Actor.AddComponentByClass is unavailable")
            local component = preview:AddComponentByClass(poseClass, false, {
                Translation = {X = 0, Y = 0, Z = 0},
                Rotation = {X = 0, Y = 0, Z = 0, W = 1},
                Scale3D = {X = 1, Y = 1, Z = 1},
            }, false)
            assert(valid(component), "Could not create the poseable mesh component")
            local original = preview.SkeletalMeshComponent
            component:SetSkeletalMesh(original.SkeletalMesh, true)
            copyPreviewMaterials(original, component)
            applyWardrobe(component, previewOutfitPath)
            component:SetForcedLOD(1)
            if staticPose then
                local matched = 0
                for _, row in ipairs(rows) do
                    if component:GetBoneIndex(FName(row[1])) >= 0 then matched = matched + 1 end
                end
                assert(matched >= math.min(#rows, component:GetNumBones()) * 0.75,
                    "This pose does not match enough bones on the selected mesh")
            end
            local applied = setPose(component, rows)
            original:SetVisibility(false, false)
            previewPoseComponent = component
            print(prefix .. string.format("Applied %d of %d snapshot bones\n", applied, #rows))
        end)
        if not ok then clearPreview(); error(failure, 0) end
    end
    register("rfportrait_apply_snapshot", applySnapshot)
    register("rfportrait_cutscene_preset", function(args)
        assert(args[1] == "tifa-costa-hand-on-hip", "Usage: rfportrait_cutscene_preset tifa-costa-hand-on-hip [Tifa mesh path]")
        table.remove(args, 1)
        applySnapshot(args)
    end)
    local function writePose(component, path, hierarchy)
        assert(valid(component.GetNumBones) and valid(component.GetBoneName) and valid(component.GetSocketTransform),
            "Bone sampling functions unavailable")
        local count = component:GetNumBones()
        assert(type(count) == "number" and count > 0 and count <= 2048, "Invalid bone count")
        local rows = {"bone\tx\ty\tz\tqx\tqy\tqz\tqw\tsx\tsy\tsz"}
        if hierarchy then
            assert(valid(component.GetParentBone), "Bone hierarchy is unavailable")
            rows[1] = rows[1] .. "\tparent"
        end
        for i = 0, count - 1 do
            local name = component:GetBoneName(i)
            local transform = component:GetSocketTransform(name, 2) -- RTS_Component
            local p, q, s = transform.Translation, transform.Rotation, transform.Scale3D
            rows[#rows + 1] = string.format("%s\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g",
                name:ToString(), p.X, p.Y, p.Z, q.X, q.Y, q.Z, q.W, s.X, s.Y, s.Z)
            if hierarchy then
                local parent = component:GetParentBone(name)
                rows[#rows] = rows[#rows] .. "\t" .. (component:GetBoneIndex(parent) >= 0 and parent:ToString() or "")
            end
        end
        local file = assert(io.open(path, "w"))
        assert(file:write(table.concat(rows, "\n"), "\n"))
        assert(file:close())
        print(prefix .. string.format("Sampled %d bones from %s into %s\n", count, component:GetFullName(), path))
    end
    register("rfportrait_sample_tifa", function(args)
        assert(#args == 0, "Usage: rfportrait_sample_tifa")
        local matches = {}
        for _, component in ipairs(FindAllOf("SkeletalMeshComponent") or {}) do
            if valid(component) and valid(component.SkeletalMesh)
                and component.SkeletalMesh:GetFullName():find("PC0002_09_Tifa_CostaClothing2", 1, true) then
                matches[#matches + 1] = component
            end
        end
        assert(#matches == 1, "Expected exactly one live Shining Spirit mesh component")
        local component = matches[1]
        writePose(component, snapshotPath)
    end)
    local poseDirectory = commandPath
    local sequence
    local sequencePaused = false
    local meshFilter = "PC0002_09_Tifa_CostaClothing2"

    local function sequenceName(player)
        local asset = valid(player.GetSequence) and player:GetSequence()
        return asset and valid(asset) and asset:GetFullName() or player:GetFullName()
    end

    local function playingSequences(includePaused)
        local candidates = {}
        for _, player in ipairs(FindAllOf("LevelSequencePlayer") or {}) do
            if valid(player) and valid(player.IsPlaying) and
                (player:IsPlaying() or (includePaused and valid(player.IsPaused) and player:IsPaused())) then
                candidates[#candidates + 1] = player
            end
        end
        return candidates
    end

    local function currentSequence()
        if valid(sequence) and sequencePaused then return sequence end
        local matches = playingSequences(true)
        assert(#matches == 1, "Expected one playing sequence. Use rfportrait_sequence list/select if several play.")
        sequence = matches[1]
        sequencePaused = not sequence:IsPlaying()
        return sequence
    end

    local function timelineFrame(qualified)
        local time = qualified.Time
        local frame = time.FrameNumber
        return (type(frame) == "number" and frame or frame.Value), qualified.Rate
    end

    local function seekSequence(target, delta)
        currentSequence()
        assert(sequencePaused and not sequence:IsPlaying(), "Pause the sequence before stepping")
        local before, rate = timelineFrame(sequence:GetCurrentTime())
        local first = timelineFrame(sequence:GetStartTime())
        local last = timelineFrame(sequence:GetEndTime())
        assert(type(before) == "number" and type(first) == "number" and type(last) == "number",
            "Sequence time could not be decoded")
        target = target or (before + delta)
        assert(target >= first and target < last, "Reached the sequence boundary")
        if valid(sequence.JumpToFrame) then
            sequence:JumpToFrame({FrameNumber = {Value = target}, SubFrame = 0})
        else
            assert(valid(sequence.SetPlaybackPosition), "Sequence jump unavailable")
            sequence:SetPlaybackPosition({
                Frame = {FrameNumber = {Value = target}, SubFrame = 0},
                PositionType = 0, UpdateMethod = 1, -- Frame, Jump
            })
        end
        local actual = timelineFrame(sequence:GetCurrentTime())
        assert(actual == target and not sequence:IsPlaying(), "Sequence did not hold the requested frame")
        print(prefix .. string.format("Cutscene stepped %d -> %d (%d/%d fps) %s\n",
            before, actual, rate.Numerator, rate.Denominator, sequenceName(sequence)))
    end

    local function toggleSequence()
        local player = currentSequence()
        if sequencePaused then
            player:Play()
            sequencePaused = false
            print(prefix .. "Cutscene resumed: " .. sequenceName(player) .. "\n")
        else
            player:Pause()

            sequencePaused = true
            local frame = timelineFrame(player:GetCurrentTime())
            print(prefix .. "Cutscene paused at frame " .. frame .. ": " .. sequenceName(player) .. "\n")
        end
    end

    register("rfportrait_sequence", function(args)
        local action = args[1]
        if action == "list" then
            for _, player in ipairs(playingSequences()) do
                print(prefix .. "Playing sequence: " .. sequenceName(player) .. "\n")
            end
        elseif action == "select" then
            assert(not sequencePaused and args[2], "Resume the current sequence before selecting another")
            local matches = {}
            for _, player in ipairs(playingSequences()) do
                if sequenceName(player):find(args[2], 1, true) then matches[#matches + 1] = player end
            end
            assert(#matches == 1, "Expected one active sequence matching " .. args[2])
            sequence = matches[1]
            sequence:Pause()

            sequencePaused = true
            print(prefix .. "Cutscene selected and paused: " .. sequenceName(sequence) .. "\n")
        elseif action == "toggle" then toggleSequence()
        elseif action == "next" then seekSequence(nil, 1)
        elseif action == "previous" then seekSequence(nil, -1)
        elseif action == "seek" then
            local frame = tonumber(args[2])
            assert(#args == 2 and frame and frame % 1 == 0, "Expected an integer sequence frame")
            seekSequence(frame)
        elseif action == "status" then
            local player = currentSequence()
            local frame, rate = timelineFrame(player:GetCurrentTime())
            local first = timelineFrame(player:GetStartTime())
            local last = timelineFrame(player:GetEndTime())
            local file = assert(io.open(poseDirectory .. "/portrait-sequence-status.tsv", "w"))
            assert(file:write(string.format("%d\t%d\t%d\t%d\t%d\t%s\n",
                first, last, frame, rate.Numerator, rate.Denominator, sequenceName(player))))
            assert(file:close())
        else error("Usage: rfportrait_sequence list|select <fragment>|toggle|next|previous|seek <frame>|status") end
    end)

    local function namedPosePath(name)
        assert(name and #name <= 80 and name:match("^[%w_-]+$"), "Use a pose name with letters, digits, hyphens or underscores")
        return poseDirectory .. "/pose-" .. name .. ".tsv"
    end

    local function closeStudio()
        local view = studioCamera
        if view then
            view.frameUpdate = nil
            if valid(view.physics) then
                pcall(function() view.physics:SQEX_Bonamik_SetEnable(false) end)
                pcall(function() view.physics:SetComponentTickEnabled(false) end)
            end
            for _, attachment in pairs(view.attachments or {}) do
                if valid(attachment) then
                    attachment:SetVisibility(false, false)
                    pcall(function() attachment:SetMasterPoseComponent(nil, true) end)
                end
            end
        end
        local ok, failure = true, nil
        if closeStudioCamera then ok, failure = pcall(closeStudioCamera) end
        clearPreview(view ~= nil)
        if not ok then error(failure, 0) end
    end

    local studioPausedScene
    local characterMeshNames = {
        PC0000 = "cloud", PC0001 = "barret", PC0002 = "tifa", PC0003 = "aerith",
        PC0004 = "redxiii", PC0005 = "yuffie", PC0007 = "caitsith", PC0009 = "zack",
        PC0010 = "sephiroth", PC0011 = "vincent", PC0012 = "cid",
    }

    local function studioMeshCatalog(character, rows)
        local characterName = characterMeshNames[character]
        local lowerId = character:lower()
        local byPath = {}
        local function add(path)
            local lowerPath = path:lower()
            local variant = path:match("/" .. character .. "_%w+_[^/]+_([^/]+)/Model/")
            local vanilla = lowerPath:find("/game/character/player/", 1, true) == 1
            if vanilla then
                if lowerPath:find("/" .. lowerId .. "_", 1, true) and lowerPath:find("/model/", 1, true) then
                    byPath[path] = variant and variant:gsub("_", " ") or path:match("%.([^%.]+)$")
                end
            elseif lowerPath:find(lowerId, 1, true) or (characterName and
                (lowerPath:match("/" .. characterName .. "[_/]") or lowerPath:match("[_/]" .. characterName .. "[_.%d/]"))) then
                byPath[path] = path:match("%.([^%.]+)$")
            end
        end
        for _, asset in ipairs(FindAllOf("SkeletalMesh") or {}) do
            if valid(asset) then
                local path = asset:GetFullName():match("^%S+ (.+)$")
                if path then add(path) end
            end
        end
        for path, name in pairs(byPath) do
            rows[#rows + 1] = "SkeletalMesh\t" .. path .. "\t" .. name
        end
    end

    local function studioCatalog(character)
        if character == "@studio" then
            return {
                "reference_pose", "session_cleanup", "view_controls_v2", "view_controls_v3",
                "lighting_presets_v1", "lighting_presets_v2", "manual_lighting_v1",
                "pose_editor_v2",
                "blender_sample_v2",
                "title_menu_v1",
                "character_tabs_v1",
                "outfit_options_v1",
                "outfit_options_v2",
                "outfit_options_v3",
            }
        end
        assert(character and character:match("^PC%d%d%d%d$"), "Select a character")
        local current = valid(studioPausedScene) and sequenceName(studioPausedScene):match("(EV_[%w_]+)%.")
        local rows = {current and ("Scene\t" .. current) or "Scene\t"}
        studioMeshCatalog(character, rows)
        for _, asset in ipairs(FindAllOf("AnimSequence") or {}) do
            if valid(asset) then
                local path = asset:GetFullName():match("^%S+ (.+)$")
                if path and path:find(character, 1, true) and path:find("/Cut/", 1, true) then
                    rows[#rows + 1] = "AnimSequence\t" .. path
                end
            end
        end
        return rows
    end

    register("rfportrait_studio_sections", function(args)
        assert(#args == 2, "Usage: rfportrait_studio_sections <character sequence object path> <character ID>")
        local asset = StaticFindObject(args[1])
        if not valid(asset) then asset = loadObjectFromPackage(args[1]) end
        assert(asset:IsA(StaticFindObject("/Script/LevelSequence.LevelSequence")), "Expected a LevelSequence")
        local owner = args[1]:match("^(.+)%.")
        local function read(get)
            local ok, value = pcall(get)
            return ok and tostring(value) or "unavailable"
        end
        print(prefix .. "Tick resolution " .. read(function() return asset.MovieScene.TickResolution.Numerator end)
            .. "/" .. read(function() return asset.MovieScene.TickResolution.Denominator end) .. "\n")
        local output = {}
        local found, inSequence = 0, 0
        for _, section in ipairs(FindAllOf("MovieSceneSkeletalAnimationSection") or {}) do
            found = found + 1
            if valid(section) and section:GetFullName():find(owner, 1, true) then
                inSequence = inSequence + 1
                local animation = section.Params.Animation
                if valid(animation) and animation:GetFullName():find("_" .. args[2] .. "_", 1, true) then
                    local line = table.concat({
                        animation:GetFullName(),
                        read(function() return section.SectionRange.Value.LowerBound.Value.Value end),
                        read(function() return section.SectionRange.Value.UpperBound.Value.Value end),
                        read(function() return section.Params.StartFrameOffset.Value end),
                        read(function() return section.Params.FirstLoopStartFrameOffset.Value end),
                        read(function() return section.Params.PlayRate end),
                    }, "\t")
                    output[#output + 1] = line
                end
            end
        end
        assert(#output > 0, string.format("No animation sections for the selected character (%d in this sequence, %d loaded)", inSequence, found))
        table.sort(output)
        local file = assert(io.open(poseDirectory .. "/portrait-studio-sections.tsv", "w"))
        assert(file:write(table.concat(output, "\n"), "\n"))
        assert(file:close())
    end)

    local function resumeStudioScene()
        if valid(studioPausedScene) and not studioPausedScene:IsPlaying() then studioPausedScene:Play() end
        if sequence == studioPausedScene then sequencePaused = false end
        studioPausedScene = nil
    end

    local function readStudioBone(component, name)
        local transform = component:GetSocketTransform(name, 2)
        local p, q, s = transform.Translation, transform.Rotation, transform.Scale3D
        return {
            Translation = {X = p.X, Y = p.Y, Z = p.Z},
            Rotation = {X = q.X, Y = q.Y, Z = q.Z, W = q.W},
            Scale3D = {X = s.X, Y = s.Y, Z = s.Z},
        }
    end

    local function updateStudioPose(face, actor, output)
        face, actor, output = face or studioFace, actor or preview, output or previewPoseComponent
        assert(face and valid(output), "Combined preview is unavailable")
        local body = actor.SkeletalMeshComponent
        local function multiply(a, b)
            return {
                X = a.W*b.X + a.X*b.W + a.Y*b.Z - a.Z*b.Y,
                Y = a.W*b.Y - a.X*b.Z + a.Y*b.W + a.Z*b.X,
                Z = a.W*b.Z + a.X*b.Y - a.Y*b.X + a.Z*b.W,
                W = a.W*b.W - a.X*b.X - a.Y*b.Y - a.Z*b.Z,
            }
        end
        local function inverse(q) return {X = -q.X, Y = -q.Y, Z = -q.Z, W = q.W} end
        local parent = face.parent
        local bodyHead = readStudioBone(body, parent)
        local facialHead = readStudioBone(face.component, parent)
        local bodyRotation = bodyHead.Rotation
        local faceRotation = facialHead.Rotation
        local delta = multiply(bodyRotation, inverse(faceRotation))
        local undoDelta = inverse(delta)
        -- The native bulk copy can read a null body transform buffer during animation evaluation.
        for _, entry in ipairs(face.bones) do
            local bone = entry.name
            local transform
            if entry.facial then
                transform = readStudioBone(face.component, bone)
                local t, a, b = transform.Translation, facialHead.Translation, bodyHead.Translation
                local offset = {X = t.X - a.X, Y = t.Y - a.Y, Z = t.Z - a.Z, W = 0}
                local rotated = multiply(multiply(delta, offset), undoDelta)
                transform.Translation = {X = b.X + rotated.X, Y = b.Y + rotated.Y, Z = b.Z + rotated.Z}
                transform.Rotation = multiply(delta, transform.Rotation)
            else
                transform = readStudioBone(body, bone)
            end
            output:SetBoneTransformByName(bone, transform, 1)
        end
    end

    local studioFraming = {portrait = true, aspect = 16 / 9, left = .3, top = 110 / 1440, width = .4, height = 1024 / 1440}
    -- World-space portrait widths and head anchors from portrait_render.py.
    local portraitStyles = {
        PC0003 = {width = 94}, -- Aerith
        PC0004 = {width = 103, x = .40, y = .59, yaw = 22, slope = .18}, -- Red XIII
        PC0005 = {width = 94}, -- Yuffie
        PC0007 = {width = 78}, -- Cait Sith
    }
    local defaultPortraitStyle = {width = 104}
    local defaultStudioLighting = "vanilla"
    local studioLighting = defaultStudioLighting
    local manualRig = {}
    local studioTracking = "face_chest"
    local studioFov = 45
    local function parseTransform(values, camera)
        local yaw, x, y, z, pitch, roll = (values or ""):match("^(-?%d+),(-?%d+),(-?%d+),(-?%d+),(-?%d+),(-?%d+)$")
        if camera and not yaw then
            yaw, x, y, z, pitch = (values or ""):match("^(-?%d+),(-?%d+),(-?%d+),(-?%d+),(-?%d+)$")
            roll = 0
        end
        assert(yaw, "Enter yaw, X, Y, Z, pitch and roll")
        yaw, x, y, z, pitch, roll = tonumber(yaw), tonumber(x), tonumber(y), tonumber(z), tonumber(pitch), tonumber(roll)
        local xzLimit, yLimit = 100, 250
        if camera then xzLimit, yLimit = 400, 400 end
        assert(math.abs(yaw) <= 180 and math.abs(x) <= xzLimit and math.abs(y) <= yLimit
            and math.abs(z) <= xzLimit and math.abs(pitch) <= 30 and math.abs(roll) <= 180,
            "Transform outside its range")
        return {yaw = yaw, x = x, y = y, z = z, pitch = pitch, roll = roll}
    end
    local zeroModelTransform = {yaw = 0, x = 0, y = 0, z = 0, pitch = 0, roll = 0}
    local function setStudioModelTransform(view, transform)
        local previous = view.modelTransform or zeroModelTransform
        if transform.x == previous.x and transform.y == previous.y and transform.z == previous.z
            and transform.yaw == previous.yaw and transform.pitch == previous.pitch and transform.roll == previous.roll then
            return
        end
        local location = preview:K2_GetActorLocation()
        local rotation = view.originalModelRotation or preview:K2_GetActorRotation()
        local baseRotation = {Yaw = rotation.Yaw, Pitch = rotation.Pitch, Roll = rotation.Roll}
        assert(preview:K2_TeleportTo({
            X = location.X - previous.x + transform.x,
            Y = location.Y - previous.y + transform.y,
            Z = location.Z - previous.z + transform.z,
        }, {
            Yaw = baseRotation.Yaw + transform.yaw,
            Pitch = baseRotation.Pitch + transform.pitch,
            Roll = baseRotation.Roll + transform.roll,
        }), "Could not move the preview model")
        view.originalModelRotation = baseRotation
        view.modelTransform = transform
    end
    local studioLightPresets = {
        soft = {{175, -52, 80, 16000, 1, 1, 1}, {190, 105, 50, 2400, 1, 1, 1}},
        neutral = {{150, -80, 40, 9500, 1, 1, 1}},
        gold = {{150, -80, 40, 24000, 1, 1, 1}, {165, 35, 18, 8700, 1, .86, .79}},
        -- Front, side, and height in cm, then intensity, linear RGB, and optional cast shadows.
        vanilla = {{185, -105, 145, 23500, 1, .91, .82, true}, {200, 115, 65, 5300, .87, .91, 1}},
        blue_daylight = {{170, -65, 105, 16400, .63, .81, 1}, {190, 110, 50, 4700, .84, .93, 1}},
        amber_softbox = {{165, -55, 90, 15700, 1, .72, .45}, {180, 85, 45, 5400, 1, .88, .72}},
        cool_rim = {{155, -55, 90, 11500, 1, .94, .87}, {-95, 105, 110, 15000, .48, .69, 1}},
        side = {{65, -155, 100, 19000, 1, .92, .84, true}},
        none = {},
    }
    studioLightPresets.gold_bright = studioLightPresets.gold
    studioLightPresets.manual = {}

    local parkedPreviews = {}
    local portraitBatch = false
    local activeSlot = 1
    local groupSide
    local characterSpacing = 155

    local function arrangeCharacters(view)
        if portraitBatch then return 1 end
        if not next(parkedPreviews) and previewOffset == 0 then return 1 end
        local actors = {}
        if valid(preview) then actors[1] = {id = activeSlot, actor = preview, offset = previewOffset} end
        for id, slot in pairs(parkedPreviews) do
            if valid(slot.actor) then
                actors[#actors + 1] = {id = id, actor = slot.actor, offset = slot.offset}
            end
        end
        table.sort(actors, function(left, right) return left.id < right.id end)
        if #actors > 1 and not groupSide then
            local yaw = math.rad(view.baseHeading or view.heading)
            groupSide = {X = -math.sin(yaw), Y = math.cos(yaw)}
        end
        if groupSide and previewNeedsStageAnchor then
            for _, item in ipairs(actors) do
                if item.id ~= activeSlot then
                    local slot = parkedPreviews[item.id]
                    local position = item.actor:K2_GetActorLocation()
                    local transform = slot.settings and slot.settings.model or zeroModelTransform
                    local own = view.modelTransform or zeroModelTransform
                    if preview:K2_TeleportTo({
                        X = position.X - groupSide.X * item.offset - transform.x + own.x,
                        Y = position.Y - groupSide.Y * item.offset - transform.y + own.y,
                        Z = position.Z - slot.elevation + previewElevation - transform.z + own.z,
                    }, preview:K2_GetActorRotation()) then
                        previewOffset, previewNeedsStageAnchor = 0, false
                        for _, active in ipairs(actors) do
                            if active.id == activeSlot then active.offset = 0; break end
                        end
                    end
                    break
                end
            end
        end
        for index, item in ipairs(actors) do
            local offset = (index - (#actors + 1) / 2) * characterSpacing
            local delta = offset - item.offset
            if delta ~= 0 and groupSide then
                local position = item.actor:K2_GetActorLocation()
                local moved = item.actor:K2_TeleportTo({
                    X = position.X + groupSide.X * delta,
                    Y = position.Y + groupSide.Y * delta, Z = position.Z,
                }, item.actor:K2_GetActorRotation())
                if moved then
                    if item.id == activeSlot then previewOffset = offset
                    else parkedPreviews[item.id].offset = offset end
                end
            end
        end
        if #actors <= 1 then groupSide = nil end
        return #actors
    end

    local function portraitHeading(mesh, mode, modelFacing)
        if mode == "fixed" then return end
        local function landmark(name)
            local bone = FName(name)
            if mesh:GetBoneIndex(bone) >= 0 then return mesh:GetSocketTransform(bone, 0).Translation end
        end
        local function heading(dx, dy)
            if dx * dx + dy * dy > 0.01 then return math.deg(math.atan(dy, dx)) end
        end
        local left, right, nose = landmark("L_Eye"), landmark("R_Eye"), landmark("C_Nose_a")
        local face = left and right and nose and heading(
            nose.X - (left.X + right.X) / 2, nose.Y - (left.Y + right.Y) / 2)
        if mode ~= "face_chest" and mode ~= "chest" then return face end
        local shoulderL, shoulderR = landmark("L_Shoulder_a"), landmark("R_Shoulder_a")
        local chest = shoulderL and shoulderR and heading(
            shoulderR.Y - shoulderL.Y, shoulderL.X - shoulderR.X)
        if mode == "chest" then return chest end
        if not face or not chest then return face or chest end
        local difference = (chest - face + 180) % 360 - 180
        -- Disambiguate the shoulder normal against the face for batch alignment.
        if modelFacing and math.abs(difference) > 90 then
            difference = (difference + 360) % 360 - 180
        end
        return face + difference / 2
    end

    local function orientPortraitActor(actor, target)
        if not target then return nil end
        local delta = (-target + 180) % 360 - 180
        if math.abs(delta) > .1 then
            local origin, rotation = actor:K2_GetActorLocation(), actor:K2_GetActorRotation()
            assert(actor:K2_TeleportTo(origin, {
                Pitch = rotation.Pitch, Yaw = rotation.Yaw + delta, Roll = rotation.Roll,
            }), "Could not orient the portrait model")
        end
        return delta
    end

    local function updateStudioCamera(modelFacing)
        local view = studioCamera
        assert(view and valid(view.actor) and valid(preview), "Preview camera is unavailable")
        local count = arrangeCharacters(view)
        local group = count > 1 and not view.soloCapture
        local mesh = valid(previewPoseComponent) and previewPoseComponent or preview.SkeletalMeshComponent
        local aim = preview:K2_GetActorLocation()
        local x, y, z = aim.X, aim.Y, aim.Z + 85
        local headBone = FName("C_Head_a")
        local head
        if mesh:GetBoneIndex(headBone) >= 0 then
            head = mesh:GetSocketTransform(headBone, 0).Translation
            x, y, z = head.X, head.Y, head.Z - 35
        end
        view.baseHeading = view.baseHeading or view.heading
        local target = portraitHeading(mesh, modelFacing and "face_chest" or studioTracking, modelFacing)
        local model = view.modelTransform or zeroModelTransform
        if modelFacing then
            if not target then return nil end
            if modelFacing == "verify" then
                local camera = view.actor:K2_GetActorLocation()
                local anchor = head or aim
                local dx, dy = camera.X - anchor.X, camera.Y - anchor.Y
                assert(dx * dx + dy * dy > .01, "Could not measure portrait camera heading")
                local direction = math.deg(math.atan(dy, dx))
                return math.abs((target - direction + 180) % 360 - 180)
            end
            local delta = orientPortraitActor(preview, target)
            view.heading, view.framed = 0, false
            return delta
        end
        target = target and (target - model.yaw) or view.baseHeading
        if portraitBatch and view.batchFraming then target = 0 end
        local turn = (target - view.heading + 180) % 360 - 180
        view.heading = view.framed and (view.heading + turn * 0.35) or target
        view.framed = true
        local lightX, lightY, lightZ = x, y, z
        local frame = studioFraming
        local style
        if frame.portrait and head and not group then
            local character = frame.character or mesh.SkeletalMesh:GetFullName():match("PC%d%d%d%d")
            style = portraitStyles[character] or defaultPortraitStyle
        end
        local offsets = view.offsets
        local elevation = view.manualElevation or (style and math.deg(math.atan(style.slope or .045)) or 4)
        elevation = elevation + (offsets and offsets.tilt or 0)
        local direction = portraitBatch and view.batchFraming and 0
            or view.heading + view.orbit + (style and style.yaw or 0)
        local yaw = math.rad(direction)
        local pitch = math.rad(elevation)
        local forwardX, forwardY = math.cos(yaw), math.sin(yaw)
        local tanHalfFov = style and math.tan(math.rad(view.actor.CameraComponent.FieldOfView / 2))
        -- Use the default lens for distance so the FOV slider can zoom the portrait.
        local automaticDistance = style and style.width / (2 * math.tan(math.rad(45 / 2)) * frame.width) or 380
        if group and groupSide then
            x, y = x - groupSide.X * previewOffset, y - groupSide.Y * previewOffset
            lightX, lightY = x, y
            local halfSpan = (count - 1) * characterSpacing / 2 + 115
            local lens = math.tan(math.rad(view.actor.CameraComponent.FieldOfView / 2))
            local availableWidth = frame.portrait and frame.width or 1
            automaticDistance = math.max(automaticDistance, halfSpan / (lens * availableWidth) + 80)
        end
        local distance = math.max(80, (view.manualDistance or automaticDistance) + (offsets and offsets.y or 0))
        if style then
            local viewportWidth = 2 * distance * tanHalfFov
            local right = (.5 - frame.left - (style.x or .485) * frame.width) * viewportWidth
            local up = (frame.top + (style.y or .19) * frame.height - .5) * viewportWidth / frame.aspect
            x = head.X + forwardY * right - forwardX * math.sin(pitch) * up
            y = head.Y - forwardX * right - forwardY * math.sin(pitch) * up
            z = head.Z + math.cos(pitch) * up
        end
        x, y, z = x - model.x, y - model.y, z - model.z
        if offsets then
            local pitchSine = math.sin(pitch)
            x = x + forwardY * offsets.x - forwardX * pitchSine * offsets.z
            y = y - forwardX * offsets.x - forwardY * pitchSine * offsets.z
            z = z + math.cos(pitch) * offsets.z
        end
        view.elevation, view.distance = elevation, distance
        local horizontal = math.cos(pitch) * distance
        local rotation = {Pitch = -elevation + (view.lookPitch or 0),
            Yaw = direction + 180 + (view.lookYaw or 0), Roll = view.roll or 0}
        assert(view.actor:K2_TeleportTo({
            X = x + forwardX * horizontal,
            Y = y + forwardY * horizontal,
            Z = z + math.sin(pitch) * distance,
        }, rotation),
            "Could not move the preview camera")
        for i, setting in ipairs(studioLightPresets[studioLighting]) do
            local light = view.lights[i]
            if valid(light) then
                local front, side, height = table.unpack(setting)
                light:K2_TeleportTo({
                    X = lightX + forwardX * front - forwardY * side,
                    Y = lightY + forwardY * front + forwardX * side,
                    Z = lightZ + height + math.sin(pitch) * front,
                }, {Pitch = -elevation, Yaw = direction + 180, Roll = 0})
            end
        end
        if studioLighting == "manual" then
            for i, setting in ipairs(manualRig) do
                local light = view.manualLights[i]
                if valid(light) then
                    local front, side, height, tilt, turn, roll = table.unpack(setting)
                    light:K2_TeleportTo({
                        X = lightX + forwardX * front - forwardY * side,
                        Y = lightY + forwardY * front + forwardX * side,
                        Z = lightZ + height + math.sin(pitch) * front,
                    }, {Pitch = -elevation + tilt, Yaw = direction + 180 + turn, Roll = roll})
                end
            end
        end
        view.target = {X = x, Y = y, Z = z}
    end

    local function applyManualLights(view, rig)
        local lights = view.manualLights
        for i = #lights, #rig + 1, -1 do
            if valid(lights[i]) then lights[i]:K2_DestroyActor() end
            lights[i] = nil
        end
        for i, setting in ipairs(rig) do
            local light = lights[i]
            if not valid(light) then
                local class = StaticFindObject("/Script/Engine.SpotLight")
                assert(valid(class), "Studio spotlight class is unavailable")
                light = view.actor:GetWorld():SpawnActor(class,
                    view.actor:K2_GetActorLocation(), view.actor:K2_GetActorRotation())
                assert(valid(light), "Could not spawn a Studio spotlight")
                lights[i] = light
            end
            local component = light.SpotLightComponent
            if not valid(component) then component = light.LightComponent end
            assert(valid(component), "Studio spotlight component is unavailable")
            component:SetMobility(2)
            component:SetAttenuationRadius(1800)
            component:SetCastShadows(false)
            component.bUseTemperature = true
            component:SetTemperature(setting[8])
            component:SetIntensity(setting[7])
        end
    end

    local function setStudioLighting(mode)
        local rig = assert(studioLightPresets[mode], "Choose a Studio lighting preset")
        local gold = mode == "gold" or mode == "gold_bright"
        if gold then
            local loaded = pcall(loadNightLookup)
            assert(loaded, "Amber Night needs the stock night LUT or the installed RetroFITSNightGrade asset")
        end
        local view = studioCamera
        if view then
            applyNightGrade(view.actor, gold and "full" or "off", mode == "gold_bright" and -3.2 or nil)
            for i, light in ipairs(view.lights) do
                local component = light.PointLightComponent
                local setting = rig[i]
                component:SetAttenuationRadius(mode == "soft" and 600 or view.radii[i])
                component:SetCastShadows(setting ~= nil and setting[8] == true)
                component:SetIntensity(setting and setting[4] or 0)
                if setting then
                    component:SetLightColor({R = setting[5], G = setting[6], B = setting[7], A = 1}, false)
                end
            end
            applyManualLights(view, mode == "manual" and manualRig or {})
        end
        studioLighting = mode
        if view then updateStudioCamera() end
        print(prefix .. "Studio lighting preset: " .. mode .. "\n")
        return {mode}
    end

    local function studioCameraSettings()
        if not studioCamera then return {} end
        return {string.format("%.0f\t%.0f\t%.0f",
            studioCamera.orbit, studioCamera.elevation, studioCamera.distance)}
    end

    local function studioViewAdjustments(view)
        if not view then return end
        return {yaw = view.orbit, elevation = view.manualElevation, distance = view.manualDistance,
            offsets = view.offsets, roll = view.roll, lookYaw = view.lookYaw, lookPitch = view.lookPitch,
            model = view.modelTransform}
    end

    local function applyStudioViewAdjustments(view, settings)
        view.orbit = settings and settings.yaw or 0
        view.manualElevation = settings and settings.elevation
        view.manualDistance = settings and settings.distance
        view.offsets = settings and settings.offsets
        view.roll = settings and settings.roll or 0
        view.lookYaw = settings and settings.lookYaw or 0
        view.lookPitch = settings and settings.lookPitch or 0
        if settings and settings.model then setStudioModelTransform(view, settings.model) end
    end

    local function addStudioAttachment(path, source)
        local asset = loadAsset(path, "SkeletalMesh")
        local attachment = preview:AddComponentByClass(StaticFindObject("/Script/Engine.SkeletalMeshComponent"), false, {
            Translation = {X = 0, Y = 0, Z = 0},
            Rotation = {X = 0, Y = 0, Z = 0, W = 1},
            Scale3D = {X = 1, Y = 1, Z = 1},
        }, false)
        assert(valid(attachment), "Could not create the outfit attachment component")
        attachment:SetSkeletalMesh(asset, true)
        attachment:SetForcedLOD(1)
        assert(valid(attachment.SetMasterPoseComponent), "Native attachment pose following is unavailable")
        attachment:SetMasterPoseComponent(source, true)
        print(prefix .. asset:GetFullName() .. " now follows " .. source:GetFullName() .. "\n")
        return attachment
    end

    local function syncStudioAttachments(view)
        local body = preview.SkeletalMeshComponent
        local path = view.modelPath
        local desired = {}
        if isCloudBloodOverlay(path) or path:lower() == aerithBloodMesh then
            desired[path] = true
        elseif path:lower() == cloudStandardMesh:lower() then
            local options = previewWardrobes[path:lower()]
            for index in pairs(options and options.attachments or {}) do
                local mesh = string.format("PC0000_%02d", index)
                local overlay = string.format("/Game/Character/Player/%s_Cloud_CutBrood%s/Model/%s.%s",
                    mesh, bloodOverlayNames[index], mesh, mesh)
                desired[overlay] = true
            end
        elseif body.SkeletalMesh:GetFullName():lower():find("/pc0002_00_tifa_standard/model/pc0002_00.", 1, true) then
            desired["/Game/Character/Weapon/WE0002_00_Tifa_LeatherGlove/Model/WE0002_00.WE0002_00"] = true
        end

        local source = valid(previewPoseComponent) and previewPoseComponent or body
        local attachments = view.attachments or {}
        view.attachments = attachments
        for asset, attachment in pairs(attachments) do
            if valid(attachment) then attachment:SetVisibility(desired[asset] == true, false) end
        end
        for asset in pairs(desired) do
            if not valid(attachments[asset]) then attachments[asset] = addStudioAttachment(asset, source) end
        end
    end

    local studioPhysicsRequested = true
    local studioWindRequested = false
    local savedPose
    local renderSavedPose
    local function markPhysicsSettling(view, actor)
        local clock = StaticFindObject("/Script/Engine.Default__GameplayStatics")
        if valid(clock) and valid(clock.GetRealTimeSeconds) then
            local world = (actor or preview):GetWorld()
            view.physicsReady = clock:GetRealTimeSeconds(world) + (view.twoSecondFreeze and 2 or 0.45)
            view.physicsClock, view.physicsWorld = clock, world
        end
    end

    local function setStudioWind(view, enabled)
        local physics = view.physics
        if not valid(physics) then return end
        assert(valid(physics.SQEX_Bonamik_SetWorldWindScale), "This build does not expose preview wind control")
        local groups = {}
        for i = 0, physics:SQEX_Bonamik_GetNumGroups() - 1 do
            groups[#groups + 1] = physics:SQEX_Bonamik_GetGroupName(i)
        end
        if #groups == 0 then return end
        physics:SQEX_Bonamik_SetWorldWindScale(groups, enabled and 1 or 0, 1) -- SelfOnly; every group is listed.
        view.windEnabled = enabled
        print(prefix .. "Preview world wind scale " .. (enabled and "1" or "0") .. " on " .. #groups .. " groups\n")
    end

    local function setStudioPhysics(enabled, view, actor)
        view, actor = view or studioCamera, actor or preview
        assert(view and valid(actor), "Load a preview first")
        local body = actor.SkeletalMeshComponent
        if not enabled and not valid(view.physics) then return false end
        if not valid(view.physics) then
            local class = StaticFindObject("/Script/KBDRt.SQEX_KBD_Component")
            assert(valid(class), "Rebirth KineDriver and Bonamik component unavailable")
            local relative = {
                Translation = {X = 0, Y = 0, Z = 0},
                Rotation = {X = 0, Y = 0, Z = 0, W = 1},
                Scale3D = {X = 1, Y = 1, Z = 1},
            }
            assert(valid(actor.FinishAddComponent), "Deferred component registration unavailable")
            local component = actor:AddComponentByClass(class, false, relative, true)
            assert(valid(component), "Could not create preview Bonamik component")
            view.physics = component
            actor:FinishAddComponent(component, false, relative)
            assert(valid(component.SQEX_Bonamik_GetNumGroups), "Bonamik group check unavailable")
            print(prefix .. "Bonamik attached to " .. body:GetFullName() .. "\n")
        end
        local component = view.physics
        local groups = component:SQEX_Bonamik_GetNumGroups()
        if groups == 0 then return false end
        component:SQEX_Bonamik_SetAutoDisable(false)
        component:SQEX_Bonamik_SetEnable(enabled)
        if enabled then
            local windOk, reason = pcall(setStudioWind, view, studioWindRequested)
            if not windOk then print(prefix .. tostring(reason) .. "\n") end
            component:SQEX_Bonamik_SetFrozenState(false)
        end
        view.physicsEnabled = enabled and component:SQEX_Bonamik_IsEnable()
        if view.physicsEnabled then markPhysicsSettling(view, actor) else view.physicsReady = nil end
        view.framesAtPosition = 0
        return view.physicsEnabled
    end

    local function attachStudioFace(animation)
        local body = preview.SkeletalMeshComponent
        local mesh = body.SkeletalMesh
        assert(valid(animation.Skeleton) and animation.Skeleton:GetFullName() == mesh.Skeleton:GetFullName(),
            "Face and body must use the same skeleton")
        assert(valid(body.GetParentBone), "This character's facial hierarchy could not be read")
        local faceRoot = FName("C_FaceBase_a")
        assert(body:GetBoneIndex(faceRoot) >= 0, "This character's facial root has not been identified")
        local branch = {[faceRoot:ToString()] = true}
        local bones = {}
        local facialCount = 0
        for i = 0, body:GetNumBones() - 1 do
            local name = body:GetBoneName(i)
            local text = name:ToString()
            local facial = branch[text] or branch[body:GetParentBone(name):ToString()]
            if facial then
                branch[text] = true
                facialCount = facialCount + 1
            end
            bones[#bones + 1] = {name = FName(text), facial = facial}
        end
        assert(facialCount > 1, "No facial bones were found below the facial root")
        print(prefix .. string.format("Identified %d facial bones for the combined preview\n", facialCount))
        local actor = preview:GetWorld():SpawnActor(StaticFindObject("/Script/Engine.SkeletalMeshActor"),
            preview:K2_GetActorLocation(), preview:K2_GetActorRotation())
        assert(valid(actor), "Could not create facial animation source")
        local component = actor.SkeletalMeshComponent
        studioFace = {actor = actor, component = component, animation = animation,
            parent = FName(body:GetParentBone(faceRoot):ToString()), bones = bones}
        actor:SetActorEnableCollision(false)
        actor:SetActorHiddenInGame(true)
        component:SetSkeletalMesh(mesh, true)
        component:SetForcedLOD(1)
        component.VisibilityBasedAnimTickOption = 0
        component.bEnableUpdateRateOptimizations = false
        component:PlayAnimation(animation, false)
        component:SetPlayRate(0)

        local output = preview:AddComponentByClass(StaticFindObject("/Script/Engine.PoseableMeshComponent"), false, {
            Translation = {X = 0, Y = 0, Z = 0},
            Rotation = {X = 0, Y = 0, Z = 0, W = 1},
            Scale3D = {X = 1, Y = 1, Z = 1},
        }, false)
        assert(valid(output) and valid(output.SetBoneTransformByName), "Could not create a combined pose component")
        previewPoseComponent = output
        output:SetSkeletalMesh(mesh, true)
        copyPreviewMaterials(body, output)
        applyWardrobe(output, previewOutfitPath)
        output:SetForcedLOD(1)
        output:SetVisibility(false, false)

    end

    local studioFrameHookInstalled
    local scrubSession, pollStudioScrub
    local function startStudioUpdates()
        local view = studioCamera
        local body = preview.SkeletalMeshComponent
        local clock = StaticFindObject("/Script/Engine.Default__GameplayStatics")
        local world = preview:GetWorld()
        local function tick()
            if studioCamera ~= view or (view.screenshotPending and not view.screenshotWarming) then return end
            local ok, failure = pcall(function()
                if view.physicsPending then
                    local initialized, enabled = pcall(setStudioPhysics, true)
                    view.physicsAttempts = (view.physicsAttempts or 0) + 1
                    if not initialized then
                        view.physicsPending = false
                        print(prefix .. "Native physics unavailable: " .. tostring(enabled) .. "\n")
                    elseif enabled or view.physicsAttempts >= 12 then
                        view.physicsPending = false
                        print(prefix .. (enabled and "Studio native physics enabled\n"
                            or "No native Bonamik groups for this preview mesh\n"))
                    end
                end
                local position = valid(previewClip) and body:GetPosition() or 0
                if position == view.lastPosition and view.framesAtPosition >= 2 and not view.physicsEnabled
                    and not view.screenshotWarming then return end
                local frames = position == view.lastPosition and view.framesAtPosition or 0
                if studioFace then
                    local facePosition = studioFace.component:GetPosition()
                    local expectedFaceTime = math.min(position, studioFace.animation.SequenceLength)
                    if math.abs(facePosition - expectedFaceTime) > 0.05 then
                        studioFace.component:SetPosition(expectedFaceTime, false)
                    end
                    updateStudioPose()
                    if not view.lastPosition then
                        previewPoseComponent:SetVisibility(true, false)
                        body:SetVisibility(false, false)
                        print(prefix .. "First combined frame evaluated\n")
                    end
                end
                updateStudioCamera()
                view.poseUpdates = (view.poseUpdates or 0) + 1
                view.lastPosition = position
                view.framesAtPosition = frames + 1
            end)
            if not ok then
                print(prefix .. "Combined preview stopped: " .. tostring(failure) .. "\n")
                closeStudio()
                return
            end
        end
        local function frame()
            if studioCamera ~= view or view.updating or not valid(world) or not valid(body) then return end
            local now = clock:GetRealTimeSeconds(world)
            -- Rebirth's world clock advances once per game frame. Its UE4SS build
            -- can run several ProcessEvent callbacks in the same frame.
            if now ~= view.lastFrameTime then
                local delta = clock:GetWorldDeltaSeconds(world)
                if delta > 0 and view.lastFrameTime then
                    view.engineFrames = (view.engineFrames or 0) + math.max(1,
                        math.floor((now - view.lastFrameTime) / delta + .5))
                end
                view.lastFrameTime = now
                view.observedFrames = (view.observedFrames or 0) + 1
                view.updating = true
                local ok, failure = pcall(function()
                    tick()
                    if studioCamera == view and not view.screenshotPending then pollStudioScrub() end
                end)
                if not ok then print(prefix .. "Studio frame update failed: " .. tostring(failure) .. "\n") end
                local pending = view.pendingCommands
                view.pendingCommands = nil
                if pending then
                    for _, action in ipairs(pending) do
                        local ok, reason = pcall(action)
                        if not ok then print(prefix .. tostring(reason) .. "\n") end
                    end
                end
                view.updating = false
            end
        end
        view.frameUpdate = frame
        view.frameActor = preview:GetAddress()
        local function fallback()
            if studioCamera ~= view or not valid(world) or not valid(body) then return end
            if not view.lastNativeFrame or clock:GetRealTimeSeconds(world) - view.lastNativeFrame > .25 then
                frame()
            end
            local idle = view.framesAtPosition and view.framesAtPosition >= 2
                and not view.physicsEnabled and not view.physicsPending and body:GetPlayRate() == 0
            ExecuteWithDelay(view.lastNativeFrame and 60 or (idle and 24 or 1),
                function() ExecuteInGameThread(fallback) end)
        end
        local system = StaticFindObject("/Script/Engine.Default__KismetSystemLibrary")
        if studioFrameHookInstalled == nil and valid(system) and valid(system.K2_SetTimer) then
            local ok, reason = pcall(RegisterHook, "/Script/Engine.Actor:ForceNetUpdate", function(context)
                local current = studioCamera
                if not current or not current.frameUpdate then return end
                local actor = context:get()
                if not valid(actor) or actor:GetAddress() ~= current.frameActor then return end
                current.lastNativeFrame = current.frameTime()
                current.frameUpdate()
            end)
            studioFrameHookInstalled = ok
            if not ok then print(prefix .. "Studio frame hook unavailable: " .. tostring(reason) .. "\n") end
        end
        if studioFrameHookInstalled then
            -- UE4.26 has no reflected next-tick delegate in this loader. The timer invokes
            -- a no-argument function on our non-replicating actor after the physics tick.
            local frameActor = preview
            view.frameTime = function() return clock:GetRealTimeSeconds(world) end
            local started, reason = pcall(function()
                system:K2_SetTimer(frameActor, "ForceNetUpdate", 1 / 240, true, 0, 0)
            end)
            if started then
                view.stopFrameTimer = function()
                    view.frameUpdate = nil
                    if valid(frameActor) and valid(world) and valid(system.K2_ClearTimer) then
                        local stopped, failure = pcall(function()
                            system:K2_ClearTimer(frameActor, "ForceNetUpdate")
                        end)
                        if not stopped then
                            print(prefix .. "Studio frame timer cleanup failed: " .. tostring(failure) .. "\n")
                        end
                    end
                end
            else
                print(prefix .. "Studio frame timer unavailable: " .. tostring(reason) .. "\n")
            end
        end
        ExecuteWithDelay(33, function() ExecuteInGameThread(fallback) end)
    end

    local studioActions = {
        catalog = studioCatalog,
        refresh_status = function()
            local view = assert(studioCamera, "Load a preview first")
            return {string.format("source=%s observed=%d estimated_engine=%d pose=%d",
                view.lastNativeFrame and "world_timer" or "loader_poll",
                view.observedFrames or 0, view.engineFrames or 0, view.poseUpdates or 0)}
        end,
        use_scene = function(character)
            if not valid(studioPausedScene) then
                local candidates = playingSequences()
                if #candidates == 0 then return {"Waiting"} end
                if #candidates > 1 then
                    local cinematic
                    for _, player in ipairs(candidates) do
                        if sequenceName(player):find("EndCinemaSequencePlayer", 1, true) then
                            assert(not cinematic, "Several cutscenes are active. Wait until only one is playing.")
                            cinematic = player
                        end
                    end
                    assert(cinematic, "Several sequences are active. Wait until only one is playing.")
                    studioPausedScene = cinematic
                else
                    studioPausedScene = candidates[1]
                end
                studioPausedScene:Pause()
            end
            return studioCatalog(character)
        end,
        resume_scene = function()
            if closeStudioCamera then closeStudio() end
            resumeStudioScene()
            return {}
        end,
        load = function(mesh, clip, facial, deferPhysics)
            assert(mesh, "Select a mesh")
            assert(not facial or facial:match("/([^/]+)_FA%.") == clip:match("/([^/]+)%."),
                "The facial animation must match the body shot")
            if closeStudioCamera then closeStudio() end
            local facialAnimation = facial and loadAsset(facial, "AnimSequence")
            spawnPreview({mesh, clip or "", "0", "0", "0", "stage"}, not clip, true)
            local ok, failure = pcall(function()
                if facialAnimation then attachStudioFace(facialAnimation) end
                captureMainView({tostring(studioFov), "1", "1", "soft", "1"}, true)
                assert(studioCamera and valid(studioCamera.actor.K2_TeleportTo), "Camera orbit is unavailable")
                studioCamera.modelPath = mesh
                setStudioLighting(studioLighting)
                syncStudioAttachments(studioCamera)
                studioCamera.physicsPending = studioPhysicsRequested and not deferPhysics
                startStudioUpdates()
            end)
            if not ok then closeStudio(); error(failure, 0) end
            if not clip then return {} end
            return {string.format("%.6f\t%.6f", 0, previewClip.SequenceLength)}
        end,
        orbit = function(yaw, elevation, distance)
            assert(studioCamera, "Load a preview first")
            yaw, elevation, distance = tonumber(yaw), tonumber(elevation), tonumber(distance)
            assert(yaw and yaw >= -180 and yaw <= 180 and elevation and elevation >= -35 and elevation <= 65
                and distance and distance >= 150 and distance <= 750, "Camera setting outside its range")
            applyStudioViewAdjustments(studioCamera, {yaw = yaw, elevation = elevation, distance = distance})
            updateStudioCamera()
            return {}
        end,
        view = function(values)
            assert(studioCamera, "Load a preview first")
            local axes, lookYaw, lookPitch = (values or ""):match("^(%-?%d+,%-?%d+,%-?%d+,%-?%d+,%-?%d+,%-?%d+),(%-?%d+),(%-?%d+)$")
            local t = parseTransform(axes or values, true)
            applyStudioViewAdjustments(studioCamera, {yaw = t.yaw, roll = t.roll,
                offsets = {x = t.x, y = t.y, z = t.z, tilt = t.pitch},
                lookYaw = math.max(-180, math.min(180, tonumber(lookYaw) or 0)),
                lookPitch = math.max(-85, math.min(85, tonumber(lookPitch) or 0))})
            updateStudioCamera()
            return {}
        end,
        model_transform = function(values)
            assert(studioCamera and valid(preview), "Load a preview first")
            setStudioModelTransform(studioCamera, parseTransform(values))
            updateStudioCamera()
            return {}
        end,
        fov = function(degrees)
            assert(studioCamera and valid(studioCamera.actor), "Load a preview first")
            degrees = tonumber(degrees)
            assert(degrees and degrees >= 15 and degrees <= 100, "Choose an FOV between 15 and 100 degrees")
            studioCamera.actor.CameraComponent.FieldOfView = degrees
            studioFov = degrees
            updateStudioCamera()
            return {}
        end,
        tracking = function(mode)
            assert(mode == "fixed" or mode == "face" or mode == "chest" or mode == "face_chest", "Choose a camera tracking mode")
            studioTracking = mode
            if studioCamera then
                studioCamera.framed = false
                updateStudioCamera()
            end
            return {}
        end,
        lighting = function(mode, encoded)
            if mode == "manual" then
                local rig = {}
                for record in (encoded or ""):gmatch("[^;]+") do
                    assert(#rig < 16, "Too many Studio lights")
                    local x, y, z, pitch, yaw, roll, intensity, temperature =
                        record:match("^(-?%d+),(-?%d+),(-?%d+),(-?%d+),(-?%d+),(-?%d+),(%d+),(%d+)$")
                    assert(x, "Invalid Studio spotlight settings")
                    local values = {tonumber(x), tonumber(y), tonumber(z), tonumber(pitch), tonumber(yaw),
                        tonumber(roll), tonumber(intensity), tonumber(temperature)}
                    for i = 1, 6 do
                        assert(math.abs(values[i]) <= (i <= 3 and 1000 or 180), "Studio spotlight transform out of range")
                    end
                    assert(values[7] <= 100000 and values[8] >= 1000 and values[8] <= 15000,
                        "Studio spotlight settings out of range")
                    rig[#rig + 1] = values
                end
                manualRig = rig
            end
            return setStudioLighting(mode)
        end,
        wind = function(mode)
            assert(mode == "on" or mode == "off", "Choose whether wind affects the preview")
            local enabled = mode == "on"
            if studioCamera then setStudioWind(studioCamera, enabled) end
            studioWindRequested = enabled
            return {enabled and "Preview wind on." or "Preview wind off."}
        end,
        framing = function(mode, character, viewport)
            assert(mode == "portrait" or mode == "full", "Choose a screenshot framing mode")
            assert(character and character:match("^PC%d%d%d%d$"), "Choose a character")
            local w, h, left, top, size = (viewport or ""):match("^(%d+),(%d+),(%d+),(%d+),(%d+)$")
            w, h, left, top, size = tonumber(w), tonumber(h), tonumber(left), tonumber(top), tonumber(size)
            assert(w and h > 0 and size > 0 and left + size <= w and top + size <= h, "Invalid screenshot crop")
            studioFraming = {portrait = mode == "portrait", character = character, aspect = w / h,
                left = left / w, top = top / h, width = size / w, height = size / h}
            if studioCamera then updateStudioCamera() end
            return studioCameraSettings()
        end,
        placement = function(mode)
            assert(mode == "stage" or mode == "world", "Choose a preview location")
            if studioCamera and valid(preview) then
                local elevation = mode == "stage" and 12000 or previewGroundOffset
                if elevation ~= previewElevation then
                    local position = preview:K2_GetActorLocation()
                    assert(preview:K2_TeleportTo({
                        X = position.X, Y = position.Y, Z = position.Z + elevation - previewElevation,
                    }, preview:K2_GetActorRotation()), "Could not move the preview to that location")
                    previewElevation = elevation
                    updateStudioCamera()
                end
            end
            for _, slot in pairs(parkedPreviews) do
                local elevation = mode == "stage" and 12000 or slot.ground
                if valid(slot.actor) and elevation ~= slot.elevation then
                    local position = slot.actor:K2_GetActorLocation()
                    if slot.actor:K2_TeleportTo({X = position.X, Y = position.Y,
                        Z = position.Z + elevation - slot.elevation}, slot.actor:K2_GetActorRotation()) then
                        slot.elevation = elevation
                    end
                end
            end
            studioPlacement = mode
            return {}
        end,
        reset_camera = function()
            assert(studioCamera, "Load a preview first")
            applyStudioViewAdjustments(studioCamera)
            updateStudioCamera()
            return studioCameraSettings()
        end,
        camera = function()
            local view = studioCamera
            assert(view and view.target, "Camera has not framed a preview")
            local t, c = view.target, view.actor:K2_GetActorLocation()
            return {string.format("%.3f\t%.3f\t%.3f\t%.3f\t%.3f\t%.3f", t.X, t.Y, t.Z, c.X, c.Y, c.Z)}
        end,
        physics = function(mode)
            assert(mode == "on" or mode == "off", "Choose whether to enable native physics")
            studioPhysicsRequested = mode == "on"
            if savedPose then
                return {renderSavedPose(savedPose)}
            end
            if studioCamera then
                if studioPhysicsRequested then
                    if studioCamera.physicsEnabled then return {"Native physics enabled"} end
                    studioCamera.physicsPending = true
                    studioCamera.physicsAttempts = 0
                else
                    studioCamera.physicsPending = false
                    setStudioPhysics(false)
                end
            end
            return {studioPhysicsRequested and "Native physics requested" or "Native physics disabled"}
        end,
        portrait_physics_hold = function(mode)
            assert(mode == "on" or mode == "off", "Choose on or off for the portrait physics hold")
            local view = studioCamera
            assert(view and view.physicsEnabled and valid(view.physics), "Preview physics is unavailable")
            local physics = view.physics
            if mode == "off" then
                if view.portraitPhysicsHold then
                    view.portraitPhysicsHold = nil
                    physics:SQEX_Bonamik_SetFrozenState(false)
                end
                return {}
            end
            assert(not view.screenshotPending, "Wait for the current screenshot")
            physics:SQEX_Bonamik_SetFrozenState(true)
            local hold = {}
            view.portraitPhysicsHold = hold
            ExecuteWithDelay(30000, function()
                ExecuteInGameThread(function()
                    if view.portraitPhysicsHold ~= hold then return end
                    view.portraitPhysicsHold = nil
                    if studioCamera == view and valid(physics) then
                        physics:SQEX_Bonamik_SetFrozenState(false)
                    end
                end)
            end)
            return {"Portrait physics frozen"}
        end,
        physics_status = function()
            local component = studioCamera and studioCamera.physics
            assert(valid(component), "Preview Bonamik component has not been created")
            local groups = component:SQEX_Bonamik_GetNumGroups()
            local names = {}
            for i = 0, groups - 1 do names[#names + 1] = component:SQEX_Bonamik_GetGroupName(i):ToString() end
            return {string.format("groups=%d enabled=%s %s", groups,
                tostring(component:SQEX_Bonamik_IsEnable()), table.concat(names, ", "))}
        end,
        physics_gravity = function(z)
            local component = studioCamera and studioCamera.physics
            assert(valid(component) and studioCamera.physicsEnabled, "Enable preview Bonamik first")
            z = tonumber(z)
            assert(z and z >= -2000 and z <= 2000, "Invalid test gravity")
            component:SQEX_Bonamik_SetGravity({X = 0, Y = 0, Z = z})
            return {}
        end,
        close = function()
            closeStudio()
            return {}
        end,
        capture = function(name)
            assert(valid(preview) and valid(previewClip) and closeStudioCamera, "Load a studio animation first")
            local view = studioCamera
            assert(not view.physicsReady or view.physicsClock:GetRealTimeSeconds(view.physicsWorld) >= view.physicsReady,
                "Wait briefly for hair and clothing to settle")
            local path = namedPosePath(name)
            local existing = io.open(path, "r")
            if existing then existing:close(); error("Pose already exists: " .. name) end
            local component = preview.SkeletalMeshComponent
            local seconds = controlPreviewClip({"pause"})
            if studioFace then updateStudioPose(); component = previewPoseComponent end
            writePose(component, path)
            local metadata = assert(io.open(path .. ".metadata.tsv", "w"))
            assert(metadata:write("clip\tseconds\tmesh\tfacial_clip\n", string.format("%s\t%.6f\t%s\t%s\n",
                previewClip:GetFullName(), seconds, component.SkeletalMesh:GetFullName(),
                studioFace and studioFace.animation:GetFullName() or "")))
            assert(metadata:close())
            return {path, string.format("%.6f\t%.6f", seconds, previewClip.SequenceLength)}
        end,
    }
    local scenePreview
    local function sceneDuration(scene)
        return scene.compact and scene.visibleDuration or scene.last - scene.first
    end

    local function originalTime(scene, position)
        if not scene.compact then return scene.first + position end
        for i, range in ipairs(scene.tracked) do
            local duration = range.last - range.first
            if position < range.offset + duration or i == #scene.tracked then
                return math.min(range.last - 0.000001, range.first + math.max(0, position - range.offset))
            end
        end
    end

    local function timelineTime(scene, seconds)
        if not scene.compact then return seconds - scene.first end
        for _, range in ipairs(scene.tracked) do
            if seconds < range.last then return range.offset + math.max(0, seconds - range.first) end
        end
        return scene.visibleDuration
    end

    local function scenePosition()
        local scene = scenePreview
        if not scene.started then return scene.position end
        return math.min(sceneDuration(scene), scene.position + scene.clock:GetRealTimeSeconds(scene.world) - scene.started)
    end

    local function sceneReply()
        local scene, position = scenePreview, scenePosition()
        local jumps = {}
        if scene.compact then
            for i = 2, #scene.tracked do jumps[#jumps + 1] = string.format("%.6f", scene.tracked[i].offset) end
        end
        return {string.format("%.6f\t%.6f\t%s\t%.6f\t%s", position,
            sceneDuration(scene), scene.shot and scene.shot.label or "",
            originalTime(scene, position), table.concat(jumps, ","))}
    end

    local function useStudioShot(scene, shot, view, automatic)
        local bodyClip = loadAsset(shot.body, "AnimSequence", automatic)
        local faceClip = shot.face and loadAsset(shot.face, "AnimSequence", automatic)
        if not view or view.modelPath ~= scene.mesh or not valid(preview) or not valid(previewClip)
            or (shot.face ~= nil) ~= (studioFace ~= nil) then
            studioActions.load(scene.mesh, shot.body, shot.face)
            if scene.viewAdjustments then
                applyStudioViewAdjustments(studioCamera, scene.viewAdjustments)
                updateStudioCamera()
            end
            return
        end
        -- Shots in the same scene use the same outfit. Keep its skeletal and
        -- physics components registered while changing their animation clips.
        local body = preview.SkeletalMeshComponent
        body:PlayAnimation(bodyClip, false)
        body:SetPlayRate(0)
        previewClip = bodyClip
        if faceClip then
            studioFace.component:PlayAnimation(faceClip, false)
            studioFace.component:SetPlayRate(0)
            studioFace.animation = faceClip
        end
        view.lastPosition = nil
    end

    local function showScenePosition(seconds, seek, quiet, automatic)
        local scene = scenePreview
        local chosen, previous, held
        local visible = false
        for _, range in ipairs(scene.visible) do
            if seconds >= range.first and seconds < range.last then visible = true; break end
        end
        if visible then
            for _, shot in ipairs(scene.shots) do
                if seconds >= shot.first and seconds < shot.last then chosen = shot; break end
                if shot.first > seconds then break end
                previous = shot
            end
            if not chosen then chosen, held = previous or scene.shots[1], true end
        end
        if chosen ~= scene.shot or (chosen and (not studioCamera or not valid(previewClip) or studioCamera.modelPath ~= scene.mesh)) then
            local oldView = studioCamera
            if oldView then scene.viewAdjustments = studioViewAdjustments(oldView) end
            scene.transitioning = true
            local ok, failure = pcall(function()
                if chosen then
                    useStudioShot(scene, chosen, oldView, automatic)
                else
                    closeStudio()
                end
            end)
            scene.transitioning = false
            if not ok then error(failure, 0) end
            scene.shot = chosen
            seek = true
        end
        if scene.held ~= held then seek = true end
        scene.held = held
        if chosen and seek then
            local localTime = math.min(previewClip.SequenceLength,
                chosen.offset + math.max(0, math.min(seconds, chosen.last) - chosen.first) * chosen.rate)
            controlPreviewClip({"seek", tostring(localTime)}, nil, quiet)
            if scene.started and not held and chosen.rate > 0 then controlPreviewClip({"play"}, chosen.rate) end
        end
    end

    studioActions.scene = function(mesh, id)
        assert(id and id:match("^%d+$"), "Invalid scene timing request")
        local path = poseDirectory .. "/studio-scene-" .. id .. ".tsv"
        local file = assert(io.open(path, "r"))
        local text = file:read("*a")
        file:close()
        os.remove(path)
        local name, first, last = text:match("^([^\t]+)\t([^\t]+)\t([^\r\n]+)")
        first, last = tonumber(first), tonumber(last)
        assert(first and last and last > first, "Invalid scene duration")
        local shots = {}
        for line in text:gmatch("[^\r\n]+") do
            local label, begin, finish, offset, rate, body, face = line:match(
                "^([^\t]+)\t([^\t]+)\t([^\t]+)\t([^\t]+)\t([^\t]+)\t([^\t]+)\t([^\t]*)$")
            if label then
                shots[#shots + 1] = {label = label, first = tonumber(begin), last = tonumber(finish),
                    offset = tonumber(offset), rate = tonumber(rate), body = body, face = face ~= "" and face or nil}
            end
        end
        local function appendRange(ranges, begin, finish)
            if not begin or not finish or finish <= begin then return end
            local prior = ranges[#ranges]
            if prior and begin <= prior.last + 0.000001 then
                prior.last = math.max(prior.last, finish)
            else
                ranges[#ranges + 1] = {first = begin, last = finish,
                    offset = prior and (prior.offset + prior.last - prior.first) or 0}
            end
        end
        local visible, tracked = {}, {}
        for begin, finish in text:gmatch("\n@visible\t([^\t\r\n]+)\t([^\t\r\n]+)") do
            appendRange(visible, tonumber(begin), tonumber(finish))
        end
        if #visible == 0 then
            for _, shot in ipairs(shots) do appendRange(visible, shot.first, shot.last) end
        end
        assert(#shots > 0, "The scene has no supported shots for this character")
        for _, range in ipairs(visible) do
            for _, shot in ipairs(shots) do
                appendRange(tracked, math.max(range.first, shot.first, first), math.min(range.last, shot.last, last))
            end
        end
        local final = assert(tracked[#tracked], "The character has no visible animation in this cutscene")
        local total = final.offset + final.last - final.first
        local controller = UEHelpers.GetPlayerController()
        local clock = StaticFindObject("/Script/Engine.Default__GameplayStatics")
        assert(valid(controller) and valid(clock) and valid(clock.GetRealTimeSeconds), "Scene clock is unavailable")
        closeStudio()
        local scene = {name = name, first = first, last = last, position = 0, shots = shots,
            compact = true, visible = visible, tracked = tracked, visibleDuration = total,
            clock = clock, world = controller:GetWorld(), mesh = mesh}
        scenePreview = scene
        local ok, failure = pcall(showScenePosition, originalTime(scene, 0), true)
        if not ok then scenePreview = nil; closeStudio(); error(failure, 0) end
        local function tick()
            if scenePreview ~= scene or not valid(scene.world) then return end
            if not studioCamera and not scene.transitioning then pollStudioScrub() end
            if scene.started and not scene.transitioning then
                local seconds = scenePosition()
                local updated, problem = pcall(showScenePosition, originalTime(scene, seconds),
                    scene.shot and scene.shot.rate < 0, nil, true)
                if not updated then
                    scene.position, scene.started = seconds, nil
                    scene.failure = tostring(problem)
                    if closeStudioCamera and valid(previewClip) then
                        pcall(controlPreviewClip, {"pause"})
                    end
                    print(prefix .. scene.failure .. "\n")
                elseif seconds >= sceneDuration(scene) then
                    scene.position, scene.started = sceneDuration(scene), nil
                    if closeStudioCamera then controlPreviewClip({"pause"}) end
                end
            end
            ExecuteWithDelay(20, function() ExecuteInGameThread(tick) end)
        end
        ExecuteWithDelay(20, function() ExecuteInGameThread(tick) end)
        return sceneReply()
    end

    local function prepareScenePlayback(scene)
        local loaded = {}
        -- Complete package loads before starting the scene clock. Automatic
        -- frame updates only switch between animation objects already loaded.
        for _, shot in ipairs(scene.shots) do
            for _, path in ipairs({shot.body, shot.face}) do
                if not loaded[path] then
                    loadAsset(path, "AnimSequence")
                    loaded[path] = true
                end
            end
        end
    end

    for _, action in ipairs({"play", "pause", "seek", "status"}) do
        studioActions[action] = function(value, live)
            if scenePreview then
                local scene = scenePreview
                assert(not scene.failure or action == "seek", scene.failure)
                if action == "play" and not scene.started then
                    if scene.position == sceneDuration(scene) then scene.position = 0 end
                    local started = scene.clock:GetRealTimeSeconds(scene.world)
                    scene.started = started
                    local ok, failure = pcall(showScenePosition, originalTime(scene, scene.position), true)
                    if not ok then
                        scene.started = nil
                        error(failure, 0)
                    end
                elseif action == "pause" and not scene.started then
                    return sceneReply()
                elseif action == "pause" or action == "seek" then
                    local seconds = action == "pause" and scenePosition() or assert(tonumber(value))
                    assert(seconds >= 0 and seconds <= sceneDuration(scene) + 0.000001, "Seek is outside the cutscene")
                    scene.position, scene.started, scene.failure = seconds, nil, nil
                    showScenePosition(originalTime(scene, seconds), true, live)
                end
                if live then return end
                if action == "seek" and studioCamera and studioCamera.physicsEnabled then
                    markPhysicsSettling(studioCamera)
                end
                return sceneReply()
            end
            assert(closeStudioCamera, "Load a studio animation first")
            local seconds, length = controlPreviewClip({action, value}, nil, live)
            if live then return end
            if action == "seek" and studioCamera.physicsEnabled then markPhysicsSettling(studioCamera) end
            return {string.format("%.6f\t%.6f", seconds, length)}
        end
    end
    pollStudioScrub = function()
        if not scrubSession or (scenePreview and scenePreview.transitioning) then return end
        local slot = poseDirectory .. "/portrait-studio-seek.tsv"
        local claimed = slot .. ".reading"
        if not os.rename(slot, claimed) then return end
        local request = io.open(claimed, "r")
        local line = request and request:read("*l")
        if request then request:close() end
        os.remove(claimed)
        if not line then return end
        local session, seconds = line:match("^(%d+)\t(%d+%.%d+)$")
        if session ~= scrubSession then return end
        local ok, failure = pcall(studioActions.seek, seconds, true)
        if not ok then print(prefix .. "Live scrub failed: " .. tostring(failure) .. "\n") end
    end
    studioActions.timeline = function(mode)
        local scene = scenePreview
        assert(scene and (mode == "character" or mode == "full"), "Load a cutscene first")
        local seconds = originalTime(scene, scenePosition())
        scene.compact = mode == "character"
        scene.position, scene.started = timelineTime(scene, seconds), nil
        showScenePosition(originalTime(scene, scene.position), true)
        return sceneReply()
    end
    local captureShot = studioActions.capture
    studioActions.capture = function(name)
        if not scenePreview then return captureShot(name) end
        studioActions.pause()
        assert(scenePreview.shot, "The character has no animation at this time")
        local result = captureShot(name)
        result[2] = sceneReply()[1]
        local metadata = assert(io.open(namedPosePath(name) .. ".scene.tsv", "w"))
        assert(metadata:write("scene\tseconds\tshot\n", string.format("%s\t%.6f\t%s\n",
            scenePreview.name, originalTime(scenePreview, scenePosition()), scenePreview.shot.label)))
        assert(metadata:close())
        return result
    end
    local hiddenParty = {}
    local function restoreParty()
        for _, actor in pairs(hiddenParty) do
            if valid(actor) then pcall(function() actor:SetActorHiddenInGame(false) end) end
        end
        hiddenParty = {}
    end

    studioActions.hide_party = function(mode)
        assert(mode == "on" or mode == "off", "Choose on or off for party visibility")
        if mode == "off" then
            restoreParty()
            return {}
        end
        if not valid(preview) then return {} end

        local world = preview:GetWorld():GetAddress()
        local previewAddress = preview:GetAddress()
        local function inWorld(actor)
            return actor and valid(actor) and actor:GetAddress() ~= previewAddress
                and valid(actor:GetWorld()) and actor:GetWorld():GetAddress() == world
        end
        local party = {}
        local controller = UEHelpers.GetPlayerController()
        local leader = valid(controller) and controller.Pawn
        if inWorld(leader) then party[leader:GetAddress()] = leader end

        local weapons = {}
        for _, component in ipairs(FindAllOf("SkeletalMeshComponent") or {}) do
            if valid(component) and valid(component.SkeletalMesh) then
                local mesh = component.SkeletalMesh:GetFullName():lower()
                local actor = component:GetOwner()
                if inWorld(actor) then
                    local key = actor:GetAddress()
                    if mesh:find("/game/character/player/", 1, true) then
                        party[key] = actor
                    elseif mesh:find("/game/character/weapon/", 1, true) then
                        weapons[key] = actor
                    end
                end
            end
        end

        local function linkedToParty(actor, followOwner)
            local seen = {}
            while inWorld(actor) do
                local key = actor:GetAddress()
                if party[key] then return true end
                if seen[key] then return false end
                seen[key] = true
                local parent = actor:GetAttachParentActor()
                if not valid(parent) and followOwner then parent = actor:GetOwner() end
                actor = parent
            end
            return false
        end

        for key, actor in pairs(weapons) do
            if linkedToParty(actor, true) then party[key] = actor end
        end
        for _, actor in ipairs(FindAllOf("Actor") or {}) do
            if inWorld(actor) and not actor.bHidden and linkedToParty(actor, false) then
                hiddenParty[actor:GetAddress()] = actor
                actor:SetActorHiddenInGame(true)
            end
        end
        return {}
    end

    local closeShot = studioActions.close
    studioActions.close = function()
        restoreParty()
        scenePreview = nil
        return closeShot()
    end
    local function discardSavedPose()
        if not savedPose then return end
        os.remove(savedPose.path)
        os.remove(savedPose.path .. ".metadata.tsv")
        savedPose = nil
    end

    local function readSavedClip(path)
        local metadata = io.open(path .. ".metadata.tsv", "r")
        if not metadata then return end
        local header, row = metadata:read("*l", "*l")
        metadata:close()
        if header ~= "clip\tseconds\tmesh\tfacial_clip" or not row then return end
        local body, seconds, _, face = row:match("^AnimSequence ([^\t]+)\t([^\t]+)\t([^\t]+)\t(.*)$")
        seconds = tonumber(seconds)
        if not body or not seconds or not (seconds >= 0 and seconds < math.huge) then return end
        return body, seconds, face:match("^AnimSequence (.+)$")
    end

    renderSavedPose = function(pose, deferPhysics)
        local viewAdjustments = studioViewAdjustments(studioCamera)
        local body, seconds, face = readSavedClip(pose.path)
        local animated = false
        if studioPhysicsRequested and body then
            local ok, failure = pcall(function()
                studioActions.load(pose.mesh, body, face, deferPhysics)
                studioActions.seek(tostring(seconds))
            end)
            if not ok then print(prefix .. "Saved pose uses stored bones: " .. tostring(failure) .. "\n") end
            animated = ok
        end
        if not animated then
            studioActions.close()
            applySnapshot({pose.mesh}, pose.path, nil, true, true)
            captureMainView({tostring(studioFov), "1", "1", "soft", "1"}, true)
            local view = studioCamera
            view.modelPath = pose.mesh
            setStudioLighting(studioLighting)
            syncStudioAttachments(view)
            updateStudioCamera()
            ExecuteWithDelay(120, function()
                ExecuteInGameThread(function()
                    if studioCamera ~= view then return end
                    updateStudioCamera()
                end)
            end)
        end
        applyStudioViewAdjustments(studioCamera, viewAdjustments)
        updateStudioCamera()
        if animated then return "Saved frame restored. Native physics requested." end
        if studioPhysicsRequested then return "Static pose loaded. Physics requires a compatible source animation." end
        return "Saved bones restored with physics off."
    end

    studioActions.editor_sample = function(id)
        assert(id and id:match("^%d+$"), "Invalid pose sample ID")
        local timing
        if scenePreview or valid(previewClip) then
            timing = studioActions.pause()[1]
            assert(not scenePreview or scenePreview.shot, "The character has no animation at this time")
        end
        assert(valid(preview) and studioCamera and studioCamera.modelPath, "Load a preview first")
        if studioFace then updateStudioPose() end
        local component = valid(previewPoseComponent) and previewPoseComponent or preview.SkeletalMeshComponent
        writePose(component, poseDirectory .. "/studio-pose-" .. id .. ".tsv", true)
        return {studioCamera.modelPath, timing}
    end

    studioActions.blender_sample = function(id, mapping)
        if mapping == "map" then
            assert(type(DumpUSMAP) == "function", "The installed UE4SS cannot generate Blender asset mappings")
            DumpUSMAP()
        end
        local sample = studioActions.editor_sample(id)
        local view = studioCamera
        local component = valid(previewPoseComponent) and previewPoseComponent or preview.SkeletalMeshComponent
        local root = component:GetBoneName(0)
        local localRotation = component:GetSocketTransform(root, 2).Rotation
        local worldRotation = component:GetSocketTransform(root, 0).Rotation
        local angle = view.actor:K2_GetActorRotation()
        local result = {sample[1], sample[2] or "", string.format(
            "%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g\t%.9g",
            angle.Pitch, angle.Yaw, angle.Roll,
            localRotation.X, localRotation.Y, localRotation.Z, localRotation.W,
            worldRotation.X, worldRotation.Y, worldRotation.Z, worldRotation.W)}
        local assets = {}
        for path, attachment in pairs(view.attachments or {}) do
            if valid(attachment) and attachment.bVisible and not attachment.bHiddenInGame then
                assets[#assets + 1] = path
            end
        end
        table.sort(assets)
        for _, path in ipairs(assets) do result[#result + 1] = path end
        return result
    end

    studioActions.saved_pose = function(mesh, id, preserveView, deferPhysics)
        assert(mesh and id and id:match("^%d+$"), "Select a mesh and a saved pose")
        if not preserveView then studioActions.close() end
        local pose = {mesh = mesh, path = poseDirectory .. "/studio-pose-" .. id .. ".tsv"}
        -- Check the snapshot exists even when it can be re-evaluated on a native animation.
        local file = assert(io.open(pose.path, "r"))
        file:close()
        savedPose = pose
        local ok, result = pcall(renderSavedPose, pose, deferPhysics)
        if not ok then discardSavedPose(); closeStudio(); error(result, 0) end
        return {result}
    end
    studioActions.editor_preview = function(mesh, id)
        assert(mesh and id and id:match("^%d+$"), "Invalid pose edit")
        local path = poseDirectory .. "/studio-pose-" .. id .. ".tsv"
        local current = savedPose
        if current and current.editor and current.mesh == mesh and valid(previewPoseComponent) then
            local ok, failure = pcall(function()
                local rows = readPose(path)
                setPose(previewPoseComponent, rows)
            end)
            if not ok then os.remove(path); error(failure, 0) end
            os.remove(current.path)
            current.path = path
            return {"updated"}
        end
        discardSavedPose()
        studioActions.saved_pose(mesh, id, true)
        savedPose.editor = true
        return {"started"}
    end
    studioActions.outfit = function(path, slot)
        if slot then
            local id = tonumber(slot)
            assert(id and (id == activeSlot or not next(parkedPreviews)), "Invalid active character tab")
            activeSlot = id
        end
        return studioActions.load(path)
    end
    studioActions.model = function(path)
        local view = studioCamera
        local scene = scenePreview
        assert(path and (view or scene), "Load an animation or saved pose first")
        if (scene and scene.mesh == path) or (view and view.modelPath == path) then
            return scene and sceneReply() or {}
        end
        local mesh = previewAppearance(path)
        local clip = previewClip
        if scene and not valid(clip) then clip = loadAsset(scene.shots[1].body, "AnimSequence") end
        if valid(clip) then
            assert(valid(mesh.Skeleton) and valid(clip.Skeleton)
                and mesh.Skeleton:GetAddress() == clip.Skeleton:GetAddress(),
                "This character model does not use the current animation's skeleton")
        end
        if scene then
            local old = scene.mesh
            local position = scenePosition()
            scene.mesh = path
            local ok, failure = pcall(showScenePosition, originalTime(scene, position), true)
            if not ok then
                scene.mesh = old
                pcall(showScenePosition, originalTime(scene, position), true)
                error(failure, 0)
            end
            return sceneReply()
        elseif savedPose then
            local old = savedPose.mesh
            savedPose.mesh = path
            local ok, result = pcall(renderSavedPose, savedPose)
            if not ok then
                savedPose.mesh = old
                pcall(renderSavedPose, savedPose)
                error(result, 0)
            end
            return {result}
        end
        local settings = studioViewAdjustments(view)
        if not valid(clip) then
            studioActions.outfit(path)
            applyStudioViewAdjustments(studioCamera, settings)
            updateStudioCamera()
            return {}
        end
        local position = preview.SkeletalMeshComponent:GetPosition()
        local rate = preview.SkeletalMeshComponent:GetPlayRate()
        local body = clip:GetFullName():match("^%S+ (.+)$")
        local face = studioFace and studioFace.animation:GetFullName():match("^%S+ (.+)$")
        studioActions.load(path, body, face)
        applyStudioViewAdjustments(studioCamera, settings)
        updateStudioCamera()
        studioActions.seek(tostring(position))
        if rate ~= 0 then controlPreviewClip({"play"}, rate) end
        return studioActions.status()
    end
    studioActions.outfit_options = function(path, values)
        assert(path and path:match("^/[%w_./-]+$"), "Invalid outfit path")
        assert(values and #values <= 32768, "Invalid outfit options")
        local options = {attachments = {}}
        local count = 0
        if values ~= "-" then
            for spec in values:gmatch("([^,]+)") do
                local kind, key, value = spec:match("^([niap])([%da-f]+)=(.+)$")
                count = count + 1
                assert(key and count <= 64, "Invalid outfit option")
                assert(value == "hidden" or value == "shown" or value:match("^/[%w_./-]+$"),
                    "Invalid outfit material")
                if kind == "p" then
                    assert(key == "0" and isZackStandardOutfit(path)
                        and (value == "shown" or value == "hidden"), "Invalid Zack material option")
                    options.zackDirty = value == "shown"
                elseif kind == "a" then
                    local index = tonumber(key)
                    assert(path:lower() == cloudStandardMesh:lower() and bloodOverlayNames[index]
                        and (value == "shown" or value == "hidden"), "Invalid Blood overlay")
                    options.attachments[index] = value == "shown" and true or nil
                else
                    local index, slot
                    if kind == "i" then
                        index = tonumber(key)
                        assert(index and index < 128, "Invalid outfit slot number")
                    else
                        assert(#key % 2 == 0 and #key <= 256, "Invalid outfit slot name")
                        slot = key:gsub("..", function(pair) return string.char(tonumber(pair, 16)) end)
                    end
                    options[#options + 1] = {index = index, slot = slot, value = value}
                end
            end
        end
        previewWardrobes[path:lower()] = count > 0 and options or nil
        if not previewOutfitPath or previewOutfitPath:lower() ~= path:lower() or not valid(preview) then
            return {}
        end
        local body = preview.SkeletalMeshComponent
        local failures = applyWardrobe(body, path)
        if valid(previewPoseComponent) then
            for _, reason in ipairs(applyWardrobe(previewPoseComponent, path)) do failures[#failures + 1] = reason end
        end
        if #failures > 0 then error(failures[1], 0) end
        if studioCamera then syncStudioAttachments(studioCamera) end
        return {}
    end

    local function takeCharacter(keepRig)
        local view = studioCamera
        local slot = {
            actor = preview, clip = previewClip, pose = previewPoseComponent, face = studioFace,
            outfit = previewOutfitPath, wardrobes = previewWardrobes,
            height = snapshotPortraitHeight, staged = stagedPreview, offset = previewOffset,
            elevation = previewElevation, ground = previewGroundOffset,
            saved = savedPose, scene = scenePreview, scrub = scrubSession,
            settings = studioViewAdjustments(view),
            rotation = view and view.originalModelRotation, path = view and view.modelPath,
            heading = view and view.baseHeading, attachments = view and view.attachments,
            physics = view and view.physics, physicsEnabled = view and view.physicsEnabled,
            physicsPending = view and view.physicsPending,
            physicsReady = view and view.physicsReady,
            physicsClock = view and view.physicsClock, physicsWorld = view and view.physicsWorld,
            frozenPhysics = view and view.portraitPhysicsHold == true,
            twoSecondFreeze = view and view.twoSecondFreeze,
            physicsMotionSamples = view and view.physicsMotionSamples,
        }
        if keepRig then
            if view.stopFrameTimer then view.stopFrameTimer() end
            studioCamera = nil
        elseif closeStudioCamera then closeStudioCamera() end
        preview, previewClip, previewPoseComponent, studioFace = nil, nil, nil, nil
        savedPose, scenePreview, scrubSession = nil, nil, nil
        previewOutfitPath, previewWardrobes = nil, {}
        previewOffset, previewNeedsStageAnchor = 0, false
        return slot
    end

    local function putCharacter(slot, rig)
        preview, previewClip, previewPoseComponent, studioFace = slot.actor, slot.clip, slot.pose, slot.face
        previewOutfitPath, previewWardrobes = slot.outfit, slot.wardrobes
        snapshotPortraitHeight, stagedPreview, previewOffset = slot.height, slot.staged, slot.offset
        previewElevation, previewGroundOffset = slot.elevation, slot.ground
        savedPose, scenePreview, scrubSession = slot.saved, slot.scene, slot.scrub
        assert(valid(preview), "The character is no longer available in this scene")
        if rig then
            studioCamera = {actor = rig.actor, lights = rig.lights, radii = rig.radii,
                manualLights = rig.manualLights, heading = 0, orbit = 0}
        else
            captureMainView({tostring(studioFov), "1", "1", "soft", "1"}, true)
        end
        local view = studioCamera
        view.modelPath, view.baseHeading, view.attachments = slot.path, slot.heading, slot.attachments
        view.originalModelRotation = slot.rotation
        view.modelTransform = slot.settings and slot.settings.model
        view.physics, view.physicsEnabled = slot.physics, slot.physicsEnabled
        if portraitBatch then
            view.physicsReady, view.physicsClock, view.physicsWorld = slot.physicsReady, slot.physicsClock, slot.physicsWorld
            view.twoSecondFreeze, view.physicsMotionSamples = slot.twoSecondFreeze, slot.physicsMotionSamples
            view.portraitPhysicsHold = slot.frozenPhysics or nil
            view.physicsFrozenBeforeSelection = slot.frozenPhysics == true
            view.orientedBeforeSelection = slot.oriented == true
        end
        view.physicsPending = not slot.twoSecondFreeze and studioPhysicsRequested
            and not view.physicsEnabled and not valid(previewPoseComponent)
        applyStudioViewAdjustments(view, slot.settings)
        if not studioPhysicsRequested and view.physicsEnabled then setStudioPhysics(false) end
        setStudioLighting(studioLighting)
        startStudioUpdates()
    end

    studioActions.batch_stage = function(key, mesh, id, freeze)
        local slot = tonumber(key)
        assert(slot and not parkedPreviews[slot] and not valid(preview), "Invalid portrait batch slot")
        if not portraitBatch then
            local controller = UEHelpers.GetPlayerController()
            assert(valid(controller) and valid(controller.PlayerCameraManager), "Portrait stage camera unavailable")
            portraitStageAnchor = valid(controller.Pawn) and controller.Pawn
                or controller.PlayerCameraManager.ViewTarget.Target
        end
        portraitBatch = true
        local result = studioActions.saved_pose(mesh, id, false, freeze)
        studioCamera.twoSecondFreeze = freeze
        if studioFace then updateStudioPose() end
        if freeze then
            studioCamera.physicsPending = studioPhysicsRequested and valid(previewClip)
        else
            local turn = updateStudioCamera(true)
            if turn and math.abs(turn) > .1 and studioCamera.physicsEnabled then markPhysicsSettling(studioCamera) end
        end
        if not freeze and studioCamera.physicsPending then
            -- If registration is still pending, the normal frame update retries on selection.
            pcall(setStudioPhysics, true)
        end
        if valid(preview.PrestreamTextures) then preview:PrestreamTextures(15.0, true, 0) end
        local parked = takeCharacter()
        parkedPreviews[slot] = parked
        parked.actor:SetActorHiddenInGame(true)
        if freeze then
            local component = parked.actor.SkeletalMeshComponent
            local bones, previous = {}, {}
            for i = 0, component:GetNumBones() - 1 do
                local bone = component:GetBoneName(i)
                local name = bone:ToString():lower()
                if name:find("hair") or name:find("skirt") or name:find("cloth") or name:find("coat") then
                    bones[#bones + 1] = bone
                end
            end
            parked.physicsMotionSamples = 0
            local attempts = 0
            local function stagedHeading()
                if parked.face and valid(parked.pose) then
                    updateStudioPose(parked.face, parked.actor, parked.pose)
                    return portraitHeading(parked.pose, "face_chest", true)
                end
                return portraitHeading(component, "face_chest", true)
            end
            local function sample()
                ExecuteInGameThread(function()
                    if parkedPreviews[slot] ~= parked or not valid(parked.actor) then return end
                    if not parked.oriented then
                        local turn = orientPortraitActor(parked.actor, stagedHeading())
                        if not turn then
                            attempts = attempts + 1
                            if attempts < 12 then ExecuteWithDelay(125, sample) end
                            return
                        end
                        if math.abs(turn) > 2 then
                            attempts = attempts + 1
                            if attempts < 12 then ExecuteWithDelay(50, sample) end
                            return
                        end
                        parked.oriented = true
                        attempts = 0
                    end
                    if not parked.physicsPending and not parked.physicsEnabled then
                        parked.ready = true
                        return
                    end
                    if not parked.physicsEnabled then
                        attempts = attempts + 1
                        local ok, enabled = pcall(setStudioPhysics, true, parked, parked.actor)
                        if not ok or (not enabled and attempts >= 12) then
                            parked.physicsPending = false
                            print(prefix .. "Parked portrait physics unavailable: "
                                .. (ok and "no active Bonamik groups" or tostring(enabled)) .. "\n")
                            parked.ready = true
                            return
                        end
                        if not enabled then
                            ExecuteWithDelay(125, sample)
                            return
                        end
                    end
                    parked.physicsPending = false
                    if not valid(parked.physics) or not parked.physicsReady then return end
                    local moved = false
                    for _, bone in ipairs(bones) do
                        local t = component:GetSocketTransform(bone, 2).Translation
                        local name = bone:ToString()
                        local prior = previous[name]
                        if prior and math.abs(t.X - prior.X) + math.abs(t.Y - prior.Y) + math.abs(t.Z - prior.Z) > .01 then
                            moved = true
                        end
                        previous[name] = {X = t.X, Y = t.Y, Z = t.Z}
                    end
                    if moved then parked.physicsMotionSamples = parked.physicsMotionSamples + 1 end
                    if parked.physicsClock:GetRealTimeSeconds(parked.physicsWorld) >= parked.physicsReady then
                        parked.physics:SQEX_Bonamik_SetFrozenState(true)
                        parked.frozenPhysics = true
                        local heading = stagedHeading()
                        if not heading or math.abs((heading + 180) % 360 - 180) > 8 then
                            if parked.reoriented then
                                parked.failure = "Staged portrait lost its facing after physics settled"
                                return
                            end
                            parked.reoriented = true
                            setStudioPhysics(false, parked, parked.actor)
                            parked.oriented, parked.frozenPhysics, parked.physicsPending = nil, nil, true
                            ExecuteWithDelay(25, sample)
                            return
                        end
                        parked.ready = true
                    else
                        ExecuteWithDelay(125, sample)
                    end
                end)
            end
            ExecuteWithDelay(250, sample)
        end
        return result
    end
    studioActions.batch_stage_frozen = function(key, mesh, id)
        return studioActions.batch_stage(key, mesh, id, true)
    end

    studioActions.batch_select = function(key)
        local index = tonumber(key)
        local slot = assert(parkedPreviews[index], "Portrait model has not been staged")
        assert(not slot.failure, slot.failure)
        if slot.twoSecondFreeze and not slot.ready then return {"waiting"} end
        local rig = studioCamera
        if rig and valid(preview) then
            assert(not rig.screenshotPending, "Wait for the current portrait")
            local previous = takeCharacter(true)
            parkedPreviews[activeSlot] = previous
            previous.actor:SetActorHiddenInGame(true)
        end
        activeSlot = index
        putCharacter(slot, rig)
        parkedPreviews[index] = nil
        local view = studioCamera
        if studioFace then updateStudioPose() end
        local turn = not view.twoSecondFreeze and updateStudioCamera(true)
        if turn and math.abs(turn) > .1 and view.physicsEnabled then markPhysicsSettling(view) end
        view.batchFraming = true
        updateStudioCamera()
        if view.twoSecondFreeze then
            local angle = updateStudioCamera("verify")
            assert(angle and angle <= 12, angle
                and string.format("Staged portrait lost its facing before reveal (%.1f degrees)", angle)
                or "Staged portrait landmarks unavailable before reveal")
        end
        slot.actor:SetActorHiddenInGame(false)
        if valid(slot.actor.PrestreamTextures) then slot.actor:PrestreamTextures(7.0, true, 0) end
        return {}
    end

    local function destroyCharacter(slot)
        if not slot then return end
        if valid(slot.physics) then
            pcall(function() slot.physics:SQEX_Bonamik_SetEnable(false) end)
            pcall(function() slot.physics:SetComponentTickEnabled(false) end)
        end
        local body, face = slot.actor, slot.face and slot.face.actor
        for _, actor in pairs({body = body, face = face}) do
            if valid(actor) then
                actor:SetActorHiddenInGame(true)
                actor.SkeletalMeshComponent:SetComponentTickEnabled(false)
            end
        end
        ExecuteWithDelay(150, function()
            ExecuteInGameThread(function()
                if valid(face) then face:K2_DestroyActor() end
                if valid(body) then body:K2_DestroyActor() end
            end)
        end)
        if slot.saved then
            os.remove(slot.saved.path)
            os.remove(slot.saved.path .. ".metadata.tsv")
        end
    end

    studioActions.batch_retire = function()
        assert(portraitBatch and valid(preview) and studioCamera
            and not studioCamera.screenshotPending, "No completed portrait model to retire")
        local rig = studioCamera
        destroyCharacter(takeCharacter(true))
        studioCamera = {actor = rig.actor, lights = rig.lights, radii = rig.radii,
            manualLights = rig.manualLights, heading = 0, orbit = 0}
        return {}
    end

    local function appendPortraitModel(key, mesh, id, freeze)
        -- The saved-pose loader uses a temporary rig. Its cleanup restores the
        -- shared camera, which stays alive across the refill.
        local rig, restore = studioCamera, closeStudioCamera
        studioCamera, closeStudioCamera, mainCaptureActive = nil, nil, false
        local ok, result = pcall(studioActions.batch_stage, key, mesh, id, freeze)
        if not ok then pcall(closeStudio) end
        studioCamera, closeStudioCamera, mainCaptureActive = rig, restore, true
        if not ok then error(result, 0) end
        return result
    end
    studioActions.batch_refill = function(key, mesh, id)
        studioActions.batch_retire()
        return appendPortraitModel(key, mesh, id)
    end
    studioActions.batch_append_frozen = function(key, mesh, id)
        return appendPortraitModel(key, mesh, id, true)
    end
    studioActions.batch_release = function(keys)
        for key in (keys or ""):gmatch("%d+") do
            local index = tonumber(key)
            if index == activeSlot then studioActions.batch_retire()
            else
                local slot = assert(parkedPreviews[index], "Completed portrait model is missing")
                parkedPreviews[index] = nil
                destroyCharacter(slot)
            end
        end
        return {}
    end

    local function refreshCharacterCamera()
        if studioCamera and valid(preview) then updateStudioCamera() end
    end

    studioActions.character_tab = function(key, mesh, remove)
        local id, removeId = tonumber(key), tonumber(remove)
        assert(id and id >= 1 and id % 1 == 0 and id ~= removeId, "Invalid character tab")
        local reloaded = false
        if id ~= activeSlot then
            assert(valid(preview) and studioCamera, "Load a preview first")
            if scenePreview or valid(previewClip) then studioActions.pause() end
            local previousId = activeSlot
            local previous = takeCharacter()
            local target = parkedPreviews[id]
            if target and not valid(target.actor) then
                destroyCharacter(target)
                target = nil
            end
            parkedPreviews[id], parkedPreviews[previousId], activeSlot = nil, previous, id
            local ok, failure = pcall(function()
                if target then putCharacter(target)
                else studioActions.load(mesh); reloaded = true end
            end)
            if not ok then
                if target then
                    if closeStudioCamera then pcall(closeStudioCamera) end
                    parkedPreviews[id] = target
                else
                    pcall(closeStudio)
                end
                activeSlot, parkedPreviews[previousId] = previousId, nil
                putCharacter(previous)
                error(failure, 0)
            end
        end
        if removeId then
            local removed = parkedPreviews[removeId]
            parkedPreviews[removeId] = nil
            destroyCharacter(removed)
        end
        refreshCharacterCamera()
        if reloaded then return {"character_reloaded"} end
        return scenePreview and sceneReply() or {}
    end

    -- Resume rebuilds the configured models after Pause releases the game view.
    studioActions.character_background = function(key, mesh, wardrobe)
        local id = tonumber(key)
        assert(id and id ~= activeSlot and not parkedPreviews[id], "Invalid background character tab")
        if scenePreview or valid(previewClip) then studioActions.pause() end
        local previousId = activeSlot
        local previous = takeCharacter()
        activeSlot, parkedPreviews[previousId] = id, previous
        local ok, failure = pcall(function()
            if wardrobe then studioActions.outfit_options(mesh, wardrobe) end
            studioActions.load(mesh)
        end)
        if ok then parkedPreviews[id] = takeCharacter()
        else pcall(closeStudio) end
        activeSlot, parkedPreviews[previousId] = previousId, nil
        putCharacter(previous)
        if not ok then error(failure, 0) end
        return {}
    end

    studioActions.pose_thumbnail = function(dimensions, id)
        assert(id and id:match("^%d+$"), "Invalid thumbnail request ID")
        local width, height = (dimensions or ""):match("^(%d+),(%d+)$")
        width, height = tonumber(width), tonumber(height)
        assert(width and width >= 80 and height >= 80 and width <= 320 and height <= 320,
            "Invalid thumbnail dimensions")
        assert(studioCamera and valid(preview), "Load a preview first")
        local controller = UEHelpers.GetPlayerController()
        local manager = controller.PlayerCameraManager
        local current = manager.ViewTarget.Target
        assert(valid(current) and current:GetFullName() == studioCamera.actor:GetFullName(),
            "The preview camera is not active in Rebirth")
        local world = preview:GetWorld()
        local captureClass = StaticFindObject("/Script/Engine.SceneCapture2D")
        local rendering = StaticFindObject("/Script/Engine.Default__KismetRenderingLibrary")
        assert(valid(captureClass) and valid(rendering), "Thumbnail capture classes unavailable")
        local position, attitude = manager:GetCameraLocation(), manager:GetCameraRotation()
        local location = {X = position.X, Y = position.Y, Z = position.Z}
        local rotation = {Pitch = attitude.Pitch, Yaw = attitude.Yaw, Roll = attitude.Roll}
        local actor = world:SpawnActor(captureClass, location, rotation)
        assert(valid(actor), "Could not spawn the thumbnail camera")
        local ok, failure = pcall(function()
            local capture = actor.CaptureComponent2D
            assert(valid(capture), "Thumbnail capture component unavailable")
            capture.bCaptureEveryFrame = false
            capture.bCaptureOnMovement = false
            capture.FOVAngle = manager:GetFOVAngle()
            capture.CaptureSource = 2 -- FinalColorLDR
            local target = rendering:CreateRenderTarget2D(world, width, height, 2,
                {R = 0, G = 0, B = 0, A = 1}, false)
            assert(valid(target), "Could not allocate the thumbnail render target")
            capture.TextureTarget = target
            capture:CaptureScene()
            rendering:ExportRenderTarget(world, target, poseDirectory, "studio-thumbnail-" .. id .. ".png")
        end)
        actor:K2_DestroyActor()
        if not ok then error(failure, 0) end
        return {}
    end

    local function captureStudioDepth(view, manager, width, height, id, takeColor, clothingOnly, silhouette, waitForColor)
        local world = preview:GetWorld()
        local captureClass = StaticFindObject("/Script/Engine.SceneCapture2D")
        local rendering = StaticFindObject("/Script/Engine.Default__KismetRenderingLibrary")
        assert(valid(captureClass) and valid(rendering), "Depth capture classes unavailable")
        local position, attitude = manager:GetCameraLocation(), manager:GetCameraRotation()
        local location = {X = position.X, Y = position.Y, Z = position.Z}
        local rotation = {Pitch = attitude.Pitch, Yaw = attitude.Yaw, Roll = attitude.Roll}
        local actor = world:SpawnActor(captureClass, location, rotation)
        assert(valid(actor), "Could not spawn the depth camera")
        local frozen, maskedMesh
        local function finish()
            if valid(maskedMesh) then maskedMesh:ShowAllMaterialSections(0) end
            if valid(actor) then actor:K2_DestroyActor() end
            if frozen and valid(view.physics) then view.physics:SQEX_Bonamik_SetFrozenState(false) end
            if view.restoreScreenshotUi then view.restoreScreenshotUi() end
            view.screenshotPending = view.restoreScreenshotQuality ~= nil or nil
        end
        local ok, failure = pcall(function()
            local capture = actor.CaptureComponent2D
            assert(valid(capture), "Depth capture component unavailable")
            assert(actor:K2_TeleportTo(location, rotation), "Could not align the depth camera with the active view")
            capture.bCaptureEveryFrame = false
            capture.bCaptureOnMovement = false
            capture.FOVAngle = manager:GetFOVAngle()
            capture.CaptureSource = 4 -- SceneDepth in R, in world units.
            capture.PrimitiveRenderMode = 2 -- Capture only the displayed character meshes.
            local mesh = valid(previewPoseComponent) and previewPoseComponent or preview.SkeletalMeshComponent
            local slots
            if clothingOnly or silhouette then
                assert(valid(mesh) and valid(mesh.SkeletalMesh), "No mesh for the clothing depth pass")
                assert(valid(mesh.ShowMaterialSection) and valid(mesh.ShowAllMaterialSections),
                    "Clothing depth section visibility is unavailable")
                slots = silhouetteMaterialSlots(mesh)
            end
            local function hideSilhouette()
                maskedMesh = mesh
                for _, slot in ipairs(slots) do
                    mesh:ShowMaterialSection(slot, -1, false, 0)
                end
            end
            if clothingOnly then hideSilhouette() end
            capture:ShowOnlyComponent(mesh)
            for _, attachment in pairs(view.attachments or {}) do
                if valid(attachment) then capture:ShowOnlyComponent(attachment) end
            end
            if not view.soloCapture and not clothingOnly and not silhouette then
                for _, slot in pairs(parkedPreviews) do
                    if valid(slot.actor) and not slot.actor.bHidden then
                        local component = valid(slot.pose) and slot.pose or slot.actor.SkeletalMeshComponent
                        if valid(component) then capture:ShowOnlyComponent(component) end
                        for _, attachment in pairs(slot.attachments or {}) do
                            if valid(attachment) then capture:ShowOnlyComponent(attachment) end
                        end
                    end
                end
            end
            local target = rendering:CreateRenderTarget2D(world, width, height, 6,
                {R = 0, G = 0, B = 0, A = 1}, false)
            assert(valid(target), "Could not allocate the floating-point depth target")
            capture.TextureTarget = target
            if view.physicsEnabled and valid(view.physics) and not view.portraitPhysicsHold then
                view.physics:SQEX_Bonamik_SetFrozenState(true)
                frozen = true
            end
            view.screenshotPending = true
            capture:CaptureScene()
            if not clothingOnly then takeColor() end
            local function exportDepth(suffix)
                assert(studioCamera == view and valid(actor) and valid(target), "The depth capture was interrupted")
                local filename = "studio-depth-" .. id .. suffix .. ".hdr"
                rendering:ExportRenderTarget(world, target, poseDirectory, filename)
                local hdr = assert(io.open(poseDirectory .. "/" .. filename, "rb"),
                    "Rebirth did not write the depth image")
                local signature = hdr:read(10)
                hdr:close()
                assert(signature == "#?RADIANCE", "Rebirth did not export Radiance depth")
            end
            local function complete(exported, reason)
                finish()
                local ready = assert(io.open(poseDirectory .. "/studio-depth-" .. id .. ".ready", "w"))
                assert(ready:write(exported and "ok" or tostring(reason):gsub("[\r\n]", " "), "\n"))
                assert(ready:close())
            end
            if waitForColor then
                -- The desktop checks the PNG has finished writing. Its marker
                -- lets us keep the UI hidden and the pose frozen through color.
                local marker = poseDirectory .. "/studio-color-" .. id .. ".ready"
                local clock = StaticFindObject("/Script/Engine.Default__GameplayStatics")
                local deadline = clock:GetRealTimeSeconds(world) + 30
                local function wait()
                    ExecuteInGameThread(function()
                        if studioCamera ~= view or not valid(world) then
                            if valid(actor) then actor:K2_DestroyActor() end
                            return
                        end
                        local color = io.open(marker, "rb")
                        if color then
                            color:close()
                            complete(pcall(exportDepth, ""))
                        elseif clock:GetRealTimeSeconds(world) >= deadline then
                            complete(false, "Rebirth did not finish the color screenshot before depth export.")
                        else
                            ExecuteWithDelay(25, wait)
                        end
                    end)
                end
                ExecuteWithDelay(25, wait)
                return
            end
            ExecuteWithDelay(1000, function()
                ExecuteInGameThread(function()
                    local exported, reason = pcall(function()
                        exportDepth("")
                        if silhouette then
                            assert(valid(mesh), "The preview mesh was removed")
                            hideSilhouette()
                            capture:CaptureScene()
                        end
                    end)
                    if exported and silhouette then
                        ExecuteWithDelay(1000, function()
                            ExecuteInGameThread(function()
                                complete(pcall(exportDepth, "-clothing"))
                            end)
                        end)
                    else
                        complete(exported, reason)
                    end
                end)
            end)
        end)
        if not ok then finish(); error(failure, 0) end
        print(prefix .. string.format("Studio %dx%d depth pass requested\n", width, height))
    end

    local screenshotQualityGroups = {
        {"ViewDistance"}, {"AntiAliasing"}, {"Shadow"}, {"PostProcess", "PostProcessing"},
        {"Texture"}, {"Effects", "VisualEffect"}, {"Foliage"}, {"Shading"}, {"SkeletalMesh"}, {"StaticMesh"},
    }

    local function startMaxScreenshotQuality(view, system, world, controller, id)
        local settingsClass = StaticFindObject("/Script/Engine.Default__GameUserSettings")
        local settings = valid(settingsClass) and valid(settingsClass.GetGameUserSettings) and settingsClass:GetGameUserSettings()
        local useSettings = settings and valid(settings) and valid(settings.ApplyNonResolutionSettings)
        local native, console = {}, {}
        for _, group in ipairs(screenshotQualityGroups) do
            local name = "sg." .. group[1] .. "Quality"
            if not valid(system.DoesConsoleVariableExist) or system:DoesConsoleVariableExist(name) then
                local live = system:GetConsoleVariableIntValue(name)
                if live < 3 then
                    local method = (group[2] or group[1]) .. "Quality"
                    local get, set
                    if useSettings then get, set = settings["Get" .. method], settings["Set" .. method] end
                    if valid(get) and valid(set) and get(settings) == live then
                        native[#native + 1] = {name = name, set = set, prior = live}
                    else
                        console[#console + 1] = {name = name, prior = live}
                    end
                end
            end
        end
        local function setQuality(entry, value)
            system:ExecuteConsoleCommand(world, entry.name .. " " .. value, controller)
        end
        local function restore()
            if view.restoreScreenshotQuality ~= restore then return end
            local problems = {}
            local function attempt(action)
                local ok, reason = pcall(action)
                if not ok then problems[#problems + 1] = tostring(reason) end
            end
            for _, entry in ipairs(native) do attempt(function() entry.set(settings, entry.prior) end) end
            if #native > 0 then attempt(function() settings:ApplyNonResolutionSettings() end) end
            for _, entry in ipairs(native) do
                if entry.consoleOverride then attempt(function() setQuality(entry, entry.prior) end) end
            end
            for _, entry in ipairs(console) do attempt(function() setQuality(entry, entry.prior) end) end
            for _, group in ipairs({native, console}) do
                for _, entry in ipairs(group) do
                    attempt(function()
                        assert(system:GetConsoleVariableIntValue(entry.name) == entry.prior, entry.name .. " restore did not read back")
                    end)
                end
            end
            view.restoreScreenshotQuality, view.qualityShotId, view.screenshotPending = nil, nil, nil
            view.screenshotWarming = nil
            if #problems > 0 then
                local message = "Could not restore screenshot quality: " .. table.concat(problems, "; ")
                print(prefix .. message .. "\n")
                return message
            end
            print(prefix .. "Studio screenshot quality restored\n")
        end
        view.restoreScreenshotQuality, view.qualityShotId = restore, id
        local ok, failure = pcall(function()
            for _, entry in ipairs(native) do entry.set(settings, 3) end
            if #native > 0 then settings:ApplyNonResolutionSettings() end
            for _, entry in ipairs(native) do
                if system:GetConsoleVariableIntValue(entry.name) ~= 3 then
                    entry.consoleOverride = true
                    setQuality(entry, 3)
                end
            end
            for _, entry in ipairs(console) do setQuality(entry, 3) end
            for _, group in ipairs({native, console}) do
                for _, entry in ipairs(group) do
                    assert(system:GetConsoleVariableIntValue(entry.name) == 3, entry.name .. " could not be raised for capture")
                    print(prefix .. string.format("Studio screenshot quality %s %d -> 3\n", entry.name, entry.prior))
                end
            end
        end)
        if not ok then
            local restoreFailure = restore()
            error(restoreFailure or failure, 0)
        end
        return restore
    end

    studioActions.screenshot_done = function(id)
        local view = studioCamera
        if view and id == view.uiShotId and view.restoreScreenshotUi then view.restoreScreenshotUi() end
        if view and id == view.characterShotId and view.restoreCharacterCapture then
            view.restoreCharacterCapture()
        end
        if view and id == view.qualityShotId then
            local failure = view.restoreScreenshotQuality()
            assert(not failure, failure)
        end
        return {}
    end

    local function hideWidget(state, widget, hidden, transparent)
        local visibility = widget:GetVisibility()
        local opacity = transparent and widget.RenderOpacity or false
        if (visibility == 1 or visibility == 2) and (not transparent or opacity == 0) then return end
        local address = widget:GetAddress()
        if not state.widgets[address] then
            state.widgets[address] = {widget, visibility, opacity, hidden}
            print(prefix .. "Studio hid " .. widget:GetFullName() .. "\n")
        end
        if visibility ~= hidden then widget:SetVisibility(hidden) end
        if transparent and opacity ~= 0 then widget:SetRenderOpacity(0) end
    end

    local titleClasses = {
        "GameTitle_C", "Startmenu_00_C", "Startmenu_btn00_C",
        "Startmenu_BtnLight_C", "Startmenu_TitleDeco_C",
    }
    local function hideTitleMenu(state)
        -- The title options are separate UMG objects owned by the game instance.
        -- Restrict changes to live instances, including the button effects in their widget trees.
        for _, class in ipairs(titleClasses) do
            for _, widget in ipairs(FindAllOf(class) or {}) do
                if valid(widget) and widget:GetFullName():find(":BP_EndGameInstance_C_", 1, true) then
                    hideWidget(state, widget, 1, true)
                end
            end
        end
    end

    local function hideGameUi(state, controller)
        local hud = valid(controller) and controller.MyHUD
        if valid(hud) and hud.bShowHUD == true then
            state.huds[hud:GetAddress()] = hud
            hud.bShowHUD = false
        end
        hideTitleMenu(state)
        local widgetLibrary = StaticFindObject("/Script/UMG.Default__WidgetBlueprintLibrary")
        local widgetClass = StaticFindObject("/Script/UMG.UserWidget")
        if valid(controller) and valid(widgetLibrary) and valid(widgetClass)
            and valid(widgetLibrary.GetAllWidgetsOfClass) then
            local widgets = {}
            widgetLibrary:GetAllWidgetsOfClass(controller, widgets, widgetClass, true)
            for _, widget in ipairs(widgets) do
                if valid(widget) then hideWidget(state, widget, 2, false) end
            end
        end
    end

    local function restoreGameUi(state)
        for _, hud in pairs(state.huds) do
            if valid(hud) then hud.bShowHUD = true end
        end
        local restored = 0
        for _, entry in pairs(state.widgets) do
            local widget, visibility, opacity, hidden = table.unpack(entry)
            if valid(widget) then
                if widget:GetVisibility() == hidden then widget:SetVisibility(visibility) end
                if type(opacity) == "number" and widget.RenderOpacity == 0 then widget:SetRenderOpacity(opacity) end
                restored = restored + 1
            end
        end
        print(prefix .. string.format("Studio restored %d viewport widgets\n", restored))
    end

    local liveGameUi
    local function setPreviewUi(mode, titleOnly)
        assert(mode == "hide" or mode == "show", "Choose hide or show for the game UI")
        if mode == "show" or (liveGameUi and liveGameUi.titleOnly ~= titleOnly) then
            local state = liveGameUi
            liveGameUi = nil
            if state then restoreGameUi(state) end
        end
        if mode == "show" then return {mode} end
        if not liveGameUi then
            local state = {huds = {}, widgets = {}, expires = os.time() + 15, titleOnly = titleOnly}
            local function refresh()
                if liveGameUi ~= state then return end
                if os.time() >= state.expires then
                    liveGameUi = nil
                    restoreGameUi(state)
                    return
                end
                local ok, failure
                if state.titleOnly then
                    ok, failure = pcall(hideTitleMenu, state)
                else
                    ok, failure = pcall(hideGameUi, state, UEHelpers.GetPlayerController())
                end
                if not ok then
                    liveGameUi = nil
                    restoreGameUi(state)
                    error(failure, 0)
                end
                ExecuteWithDelay(250, function()
                    ExecuteInGameThread(function()
                        local refreshed, problem = pcall(refresh)
                        if not refreshed then print(prefix .. "Could not hide game UI: " .. tostring(problem) .. "\n") end
                    end)
                end)
            end
            liveGameUi = state
            refresh()
        else
            liveGameUi.expires = os.time() + 15
        end
        return {mode}
    end

    studioActions.preview_ui = function(mode) return setPreviewUi(mode, false) end
    studioActions.title_menu = function(mode) return setPreviewUi(mode, true) end
    studioActions.end_studio = function()
        scrubSession = nil
        studioFov = 45
        studioLighting = defaultStudioLighting
        manualRig = {}
        local problems = {}
        for _, cleanup in ipairs({
            function() setPreviewUi("show") end,
            studioActions.close,
            resumeStudioScene,
            discardSavedPose,
            function()
                local parked = parkedPreviews
                parkedPreviews, activeSlot, groupSide = {}, 1, nil
                portraitBatch = false
                portraitStageAnchor = nil
                previewWardrobes = {}
                for _, slot in pairs(parked) do
                    local ok, failure = pcall(destroyCharacter, slot)
                    if not ok then print(prefix .. tostring(failure) .. "\n") end
                end
            end,
        }) do
            local ok, failure = pcall(cleanup)
            if not ok then problems[#problems + 1] = tostring(failure) end
        end
        if #problems > 0 then error(table.concat(problems, "; "), 0) end
        return {}
    end

    local studioOwner
    local function heartbeatPath(id)
        return poseDirectory .. "/portrait-studio-owner-" .. id .. ".txt"
    end
    local function readHeartbeat(id)
        local file = io.open(heartbeatPath(id), "r")
        if not file then return nil end
        local count = file:read("*l")
        file:close()
        return count and count:match("^%d+$")
    end
    local function retireOwner()
        local owner = studioOwner
        if not owner then return end
        studioOwner = nil
        os.remove(heartbeatPath(owner.id))
        local ok, failure = pcall(studioActions.end_studio)
        print(prefix .. (ok and "Studio owner disconnected; preview and game settings restored"
            or ("Studio disconnect cleanup failed: " .. tostring(failure))) .. "\n")
    end

    local watchdogQueued = false
    LoopAsync(1000, function()
        if studioOwner and not watchdogQueued then
            watchdogQueued = true
            ExecuteInGameThread(function()
                watchdogQueued = false
                local owner = studioOwner
                if not owner then return end
                local count = readHeartbeat(owner.id)
                if count and count ~= owner.count then
                    owner.count, owner.missed = count, 0
                else
                    owner.missed = owner.missed + 1
                    if owner.missed >= 6 then retireOwner() end
                end
            end)
        end
        return false
    end)

    local function acceptStudioOwner(args, action)
        if action == "catalog" or action == "refresh_status" then return true end
        local owner = args[#args] and args[#args]:match("^owner:(%d+)$")
        if not owner then
            -- A standalone PowerShell session can take over after a Rust client exits.
            retireOwner()
            return true
        end
        args[#args] = nil
        if #owner > 32 then return false end
        if studioOwner and studioOwner.id == owner then return true end
        local count = readHeartbeat(owner)
        if not count then return false end
        retireOwner()
        studioOwner = {id = owner, count = count, missed = 0}
        return true
    end

    local function hideScreenshotUi(view, controller, id)
        if liveGameUi and not liveGameUi.titleOnly then return end
        local state = {huds = {}, widgets = {}}
        view.uiShotId = id
        view.restoreScreenshotUi = function()
            view.restoreScreenshotUi, view.uiShotId = nil, nil
            view.screenshotPending = view.restoreScreenshotQuality ~= nil or nil
            restoreGameUi(state)
        end
        hideGameUi(state, controller)
    end

    studioActions.screenshot = function(multiplier, viewport, id)
        local flags = multiplier or "2"
        local scale = tonumber(flags:match("^%d+"))
        local highScale = flags:find(":max", 1, true)
        local waitForColor = portraitBatch and flags:find(":ready", 1, true)
        local hideUi = not flags:find(":show", 1, true)
        local solo = flags:find(":solo", 1, true) and next(parkedPreviews) ~= nil
        assert(scale == 1 or scale == 2 or scale == 4, "Screenshot scale must be 1, 2, or 4")
        assert(studioCamera and valid(preview), "Load a preview first")
        if scenePreview or valid(previewClip) then studioActions.pause() end
        assert(studioCamera and (not scenePreview or scenePreview.shot), "The character is absent at this time")
        local controller = UEHelpers.GetPlayerController()
        local current = controller.PlayerCameraManager.ViewTarget.Target
        assert(valid(current) and current:GetFullName() == studioCamera.actor:GetFullName(),
            "The preview camera is not active in Rebirth")
        local system = StaticFindObject("/Script/Engine.Default__KismetSystemLibrary")
        local view, world = studioCamera, preview:GetWorld()
        assert(not view.screenshotPending, "A screenshot is already in progress")
        local width, height
        local cropX, cropY, cropSize
        if viewport then
            local dimensions, x, y, size = viewport:match("^(%d+,%d+):crop,(%d+),(%d+),(%d+)$")
            if dimensions then
                viewport, cropX, cropY, cropSize = dimensions, tonumber(x), tonumber(y), tonumber(size)
            end
        end
        local clothingOnly = viewport and viewport:sub(-5) == ":shop"
        local silhouette = viewport and viewport:sub(-11) == ":silhouette"
        if clothingOnly then viewport = viewport:sub(1, -6) end
        if silhouette then viewport = viewport:sub(1, -12) end
        if viewport and viewport ~= "color" then
            assert(id and id:match("^%d+$"), "Invalid depth capture request")
            width, height = viewport:match("^(%d+),(%d+)$")
            width, height = tonumber(width), tonumber(height)
            assert(width and width >= 8 and height >= 8 and width * scale <= 16384 and height * scale <= 16384,
                "The depth target is too large for Rebirth. Choose a lower screenshot multiplier.")
        end
        local function takeColor()
            local command = "HighResShot " .. scale
            if cropSize then
                assert(cropSize > 0 and cropX + cropSize <= width * scale and cropY + cropSize <= height * scale,
                    "The portrait crop does not fit the screenshot")
                command = string.format("HighResShot %dx%d %d %d %d %d",
                    width * scale, height * scale, cropX, cropY, cropSize, cropSize)
            end
            system:ExecuteConsoleCommand(world, command, controller)
        end
        local function capture()
            local ok, failure = pcall(function()
                if hideUi then hideScreenshotUi(view, controller, id) end
                if width then
                    captureStudioDepth(view, controller.PlayerCameraManager, width * scale, height * scale, id,
                        takeColor, clothingOnly, silhouette, waitForColor and not clothingOnly and not silhouette)
                else
                    takeColor()
                    if view.restoreScreenshotUi then
                        local restoreUi = view.restoreScreenshotUi
                        view.screenshotPending = true
                        ExecuteWithDelay(700, function()
                            ExecuteInGameThread(function()
                                if view.restoreScreenshotUi == restoreUi then restoreUi() end
                            end)
                        end)
                    end
                end
            end)
            if not ok then
                if view.restoreScreenshotUi then view.restoreScreenshotUi() end
                error(failure, 0)
            end
            print(prefix .. string.format("Studio %dx screenshot requested\n", scale))
        end
        local function reportCaptureFailure(reason)
            if view.restoreCharacterCapture then view.restoreCharacterCapture() end
            local file = io.open(poseDirectory .. "/studio-quality-" .. id .. ".error", "w")
            if file then file:write(tostring(reason)); file:close() end
        end
        if solo then
            assert(id and id:match("^%d+$"), "Invalid single-character capture request")
            local hidden = {}
            local function restore()
                view.soloCapture, view.characterShotId, view.restoreCharacterCapture = nil, nil, nil
                view.screenshotPending = view.restoreScreenshotUi ~= nil or view.restoreScreenshotQuality ~= nil or nil
                for _, actor in ipairs(hidden) do
                    if valid(actor) then actor:SetActorHiddenInGame(false) end
                end
                if studioCamera == view then updateStudioCamera() end
            end
            view.soloCapture, view.characterShotId, view.restoreCharacterCapture = true, id, restore
            view.screenshotPending = true
            local ok, failure = pcall(function()
                for _, slot in pairs(parkedPreviews) do
                    if valid(slot.actor) and not slot.actor.bHidden then
                        hidden[#hidden + 1] = slot.actor
                        slot.actor:SetActorHiddenInGame(true)
                    end
                end
                updateStudioCamera()
            end)
            if not ok then restore(); error(failure, 0) end
        end
        if portraitBatch and not highScale then
            view.screenshotPending, view.screenshotWarming = true, true
            local checks = 0
            local function settle()
                ExecuteInGameThread(function()
                    if studioCamera ~= view or not view.screenshotWarming then return end
                    local ok, failure = pcall(function()
                        local angle = updateStudioCamera("verify")
                        local ready = (view.observedFrames or 0) >= 3 and not view.physicsPending and (not view.physicsReady
                            or view.physicsClock:GetRealTimeSeconds(view.physicsWorld) >= view.physicsReady)
                        if not ready or not angle or angle > 12 then
                            checks = checks + 1
                            assert(checks <= (view.twoSecondFreeze and 200 or 80), angle
                                and string.format("Portrait did not settle facing the rig (%.1f degrees)", angle)
                                or "The face and shoulder landmarks were unavailable")
                            if angle and angle > 12 and ready then
                                assert(not view.twoSecondFreeze,
                                    string.format("Staged portrait changed facing at handoff (%.1f degrees)", angle))
                                updateStudioCamera(true)
                                updateStudioCamera()
                                if view.physicsEnabled then markPhysicsSettling(view) end
                            end
                            ExecuteWithDelay(25, settle)
                            return
                        end
                        local measurement = assert(io.open(poseDirectory .. "/studio-portrait-angle-" .. id .. ".txt", "w"))
                        measurement:write(string.format("%.3f", angle))
                        if view.twoSecondFreeze then
                            if view.physicsEnabled and valid(view.physics) and not view.portraitPhysicsHold then
                                view.physics:SQEX_Bonamik_SetFrozenState(true)
                                view.portraitPhysicsHold = true
                            end
                            measurement:write(string.format("\t%s\t%d\t%s\t%s",
                                tostring(view.portraitPhysicsHold == true), view.physicsMotionSamples or 0,
                                tostring(view.physicsFrozenBeforeSelection == true),
                                tostring(view.orientedBeforeSelection == true)))
                        end
                        measurement:close()
                        view.screenshotWarming = nil
                        capture()
                    end)
                    if not ok then
                        view.screenshotPending, view.screenshotWarming = nil, nil
                        reportCaptureFailure(failure)
                    end
                end)
            end
            ExecuteWithDelay(25, settle)
        elseif highScale then
            assert(id and id:match("^%d+$"), "Invalid Max settings capture request")
            local restore = startMaxScreenshotQuality(view, system, world, controller, id)
            view.screenshotPending = true
            view.screenshotWarming = portraitBatch or nil
            ExecuteWithDelay(1500, function()
                ExecuteInGameThread(function()
                    if studioCamera ~= view or view.qualityShotId ~= id then return end
                    view.screenshotWarming = nil
                    local ok, failure = pcall(function()
                        if portraitBatch then
                            assert(not view.physicsPending and (not view.physicsReady
                                or view.physicsClock:GetRealTimeSeconds(view.physicsWorld) >= view.physicsReady),
                                "Portrait physics is still settling")
                        end
                        capture()
                    end)
                    if not ok then
                        local message = restore() or tostring(failure)
                        print(prefix .. message .. "\n")
                        reportCaptureFailure(message)
                    end
                end)
            end)
            ExecuteWithDelay(12000, function() ExecuteInGameThread(restore) end)
        elseif solo then
            ExecuteWithDelay(100, function()
                ExecuteInGameThread(function()
                    if studioCamera ~= view or view.characterShotId ~= id then return end
                    local ok, failure = pcall(capture)
                    if not ok then reportCaptureFailure(failure) end
                end)
            end)
        else capture() end
        return scenePreview and sceneReply() or {}
    end
    -- The loader may dispatch ProcessEvent work during skeletal ticking.
    -- Run Studio edits in the same post-physics phase as the pose update.
    local function runStudioCommand(action)
        if scenePreview and scenePreview.transitioning then
            ExecuteWithDelay(1, function()
                ExecuteInGameThread(function() runStudioCommand(action) end)
            end)
            return
        end
        local view = studioCamera
        if view and view.frameUpdate then
            view.pendingCommands = view.pendingCommands or {}
            table.insert(view.pendingCommands, action)
            return
        end
        action()
    end

    local function replyToStudio(args, preparationFailure)
        local id, action = args[1], args[2]
        assert(id and id:match("^%d+$"), "Invalid studio request ID")
        local ok, result = false, "Unsupported Studio action: " .. tostring(action)
        if studioActions[action] then
            if acceptStudioOwner(args, action) then
                if action == "load" or action == "outfit" then scenePreview = nil end
                if action == "load" or action == "outfit" or action == "scene" or action == "close"
                    or action == "saved_pose" then
                    discardSavedPose()
                end
                if preparationFailure then
                    result = preparationFailure
                else
                    ok, result = pcall(studioActions[action], args[3], args[4], args[5])
                end
                if action == "end_studio" and ok then studioOwner = nil end
            else
                result = "The Studio session has expired."
            end
        end
        if ok then
            if action == "load" or action == "scene" then scrubSession = id end
            if action == "outfit" or action == "saved_pose" or action == "editor_preview"
                or action == "close" or action == "end_studio" then scrubSession = nil end
        end
        local reply = assert(io.open(poseDirectory .. "/portrait-studio-reply.tsv", "w"))
        local detail = ok and table.concat(result, "\n") or tostring(result):gsub("[\r\n\t]", " ")
        assert(reply:write(id, "\t", ok and "ok" or "error", "\n", detail, "\n", id, "\tend\n"))
        assert(reply:close())
    end
    register("rfportrait_studio", function(args)
        local scene = scenePreview
        local failure
        local action, path = args[2], args[3]
        if path and (action == "outfit" or action == "model") then
            -- Resolve cold packages before the post-physics callback that swaps the preview.
            local ok, problem = pcall(function()
                previewAppearance(path)
                if isCloudBloodOverlay(path) or path:lower() == aerithBloodMesh then loadAsset(path, "SkeletalMesh") end
            end)
            if not ok then failure = tostring(problem) end
        elseif action == "play" and scene and not scene.started and not scene.transitioning then
            -- Package loading is dispatched from the mailbox, outside the
            -- ForceNetUpdate hook. Pose changes still run after physics.
            local ok, problem = pcall(prepareScenePlayback, scene)
            if not ok then failure = problem end
        end
        runStudioCommand(function() replyToStudio(args, failure) end)
    end)

    local function saveCutscenePose(name, filter)
        currentSequence()
        assert(sequencePaused and not sequence:IsPlaying(), "Pause the sequence before saving")
        local path = namedPosePath(name)
        local existing = io.open(path, "r")
        if existing then existing:close(); error("Pose already exists: " .. name) end
        local matches = {}
        for _, component in ipairs(FindAllOf("SkeletalMeshComponent") or {}) do
            if valid(component) and valid(component.SkeletalMesh) and component.bVisible
                and component.SkeletalMesh:GetFullName():lower():find(filter:lower(), 1, true)
                and valid(component:GetOwner()) and not component:GetOwner().bHidden then
                matches[#matches + 1] = component
            end
        end
        assert(#matches == 1, "Expected one visible mesh matching " .. filter .. "; found " .. #matches)
        local component = matches[1]
        writePose(component, path)
        local frame, rate = timelineFrame(sequence:GetCurrentTime())
        local metadata = assert(io.open(path .. ".metadata.tsv", "w"))
        assert(metadata:write("sequence\tframe\tfps_numerator\tfps_denominator\tmesh\n",
            string.format("%s\t%d\t%d\t%d\t%s\n", sequenceName(sequence), frame,
                rate.Numerator, rate.Denominator, component.SkeletalMesh:GetFullName())))
        assert(metadata:close())
    end

    register("rfportrait_pose_target", function(args)
        assert(#args == 1, "Usage: rfportrait_pose_target <unique mesh path fragment>")
        meshFilter = args[1]
        print(prefix .. "Pose capture target: " .. meshFilter .. "\n")
    end)
    register("rfportrait_save_cutscene_pose", function(args)
        assert(#args >= 1 and #args <= 2, "Usage: rfportrait_save_cutscene_pose <name> [unique mesh fragment]")
        saveCutscenePose(args[1], args[2] or meshFilter)
    end)
    register("rfportrait_apply_named_pose", function(args)
        assert(#args >= 1 and #args <= 3, "Usage: rfportrait_apply_named_pose <name> [mesh] [compatible idle]")
        applySnapshot({args[2]}, namedPosePath(args[1]), args[3])
    end)

    local function bindCutscene(key, action)
        RegisterKeyBind(key, {ModifierKey.CONTROL, ModifierKey.ALT}, function()
            ExecuteInGameThread(function()
                local ok, message = pcall(action)
                if not ok then print(prefix .. tostring(message) .. "\n") end
            end)
        end)
    end

    bindCutscene(Key.F6, toggleSequence)
    bindCutscene(Key.F7, function() seekSequence(nil, 1) end)
    bindCutscene(Key.F8, function() seekSequence(nil, -1) end)
    bindCutscene(Key.F9, function()
        currentSequence()
        assert(sequencePaused, "Pause the cutscene before saving")
        local frame = timelineFrame(sequence:GetCurrentTime())
        local name = meshFilter:gsub("[^%w_-]", "_"):sub(1, 30) .. "-" .. os.date("%Y%m%d-%H%M%S") .. "-" .. frame
        saveCutscenePose(name, meshFilter)
    end)
    bindCutscene(Key.F5, function() runStudioCommand(studioActions.close) end)


    local studioLauncherPath = commandPath .. "/portrait-studio-native-launcher.txt"

    RegisterKeyBind(Key.F10, {ModifierKey.CONTROL, ModifierKey.ALT}, function()
        local config = io.open(studioLauncherPath, "r")
        if not config then
            print(prefix .. "Set the absolute rePoser executable path in " .. studioLauncherPath .. "\n")
            return
        end

        local launcher = config:read("*l")
        config:close()
        if not launcher or not launcher:match("^[A-Za-z]:[/\\]")
            or launcher:find('[%%!"&|<>^%c]')
            or not launcher:lower():match("%.exe$") then
            print(prefix .. "Invalid rePoser executable path in " .. studioLauncherPath .. "\n")
            return
        end

        local script = io.open(launcher, "r")
        if not script then
            print(prefix .. "Studio executable not found: " .. launcher .. "\n")
            return
        end
        script:close()

        launcher = launcher:gsub("/", "\\")
        local ok = os.execute('start "" /B "' .. launcher .. '"')
        if not ok then print(prefix .. "Could not start rePoser\n") end
    end)

    commandPath = commandPath .. "/portrait-command.txt"
    LoopAsync(16, function()
        local file = io.open(commandPath, "r")
        if not file then return false end
        local command = file:read("*l")
        file:close()
        if not os.remove(commandPath) or not command then return false end
        local args = {}
        for token in command:gmatch("%S+") do args[#args + 1] = token end
        local handler = handlers[table.remove(args, 1)]
        if handler then
            ExecuteInGameThread(function() handler(args) end)
        end
        return false
    end)
    print(prefix .. "Local command file: " .. commandPath .. "\n")
end


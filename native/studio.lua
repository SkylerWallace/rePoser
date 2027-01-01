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
local prefix = "[rePoser] "

local function valid(object)
    return object ~= nil and object:IsValid()
end
local loadObjectFromPackage

local function loadAsset(path, className, automatic)
    local class = FindObject("/Script/Engine." .. className)
    assert(valid(class), "Engine class is unavailable: " .. className)
    print(prefix .. "Resolving " .. className .. " " .. path .. "\n")
    local asset = FindObject(path)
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

-- Use Unreal's reflected package loader for both stock and mounted assets.
loadObjectFromPackage = function(path)
    assert(path:match("^/[%w_./-]+$"), "Expected a game object path")
    local registry = FindObject("/Script/AssetRegistry.Default__AssetRegistryHelpers")
    assert(valid(registry) and valid(registry.GetAsset), "Asset Registry helper unavailable")
    local packageName, objectName = path:match("^(.+)%.([^%.]+)$")
    assert(packageName and objectName, "Expected a full Unreal object path")
    return registry:GetAsset({ObjectPath = FName(path)})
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
        Delay(150, function() RunOnGameThread(destroy) end)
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
    local asset = FindObject(path)
    local meshClass = FindObject("/Script/Engine.SkeletalMesh")
    if valid(asset) and asset:IsA(meshClass) then return asset end
    local pathClass = path:sub(-2) == "_C" and path or path .. "_C"
    local generated = FindObject(pathClass)
    if not valid(generated) and not valid(asset) then
        asset = loadObjectFromPackage(path)
        if valid(asset) and asset:IsA(meshClass) then return asset end
        generated = FindObject(pathClass)
    end
    if not valid(generated) then generated = loadObjectFromPackage(pathClass) end
    local characterClass = FindObject("/Script/EndGame.EndPlayerCharacter")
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
    local controller = GetPlayerController()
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

    local actorClass = FindObject("/Script/Engine.SkeletalMeshActor")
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
        Delay(math.floor(settle * 1000 + 0.5), function()
            RunOnGameThread(reportReady)
        end)
    end
end

local function listAssets(args)
    assert(#args == 1 and #args[1] >= 3, "Usage: rfportrait_assets <path fragment of at least 3 characters>")
    local fragment = args[1]:lower()
    local count = 0
    for _, className in ipairs({ "SkeletalMesh", "AnimSequence" }) do
        for _, asset in ipairs(FindObjects(className) or {}) do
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
    local class = FindObject("/Script/Engine.SceneCapture2D")
    local rendering = FindObject("/Script/Engine.Default__KismetRenderingLibrary")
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
            local lightClass = FindObject("/Script/Engine.PointLight")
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
        Delay(warmupMs, function()
            RunOnGameThread(function()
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
                Delay(500, function()
                    RunOnGameThread(function()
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
    local controller = GetPlayerController()
    assert(valid(controller), "Player controller unavailable")
    local manager = controller.PlayerCameraManager
    local original = valid(manager) and manager.ViewTarget.Target
    assert(valid(original), "Could not identify the original view target")
    local world = preview:GetWorld()
    local class = FindObject("/Script/Engine.CameraActor")
    local system = FindObject("/Script/Engine.Default__KismetSystemLibrary")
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
            local reflectionClass = FindObject("/Script/Engine.SphereReflectionCapture")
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
            local skyClass = FindObject("/Script/Engine.SkyLight")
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
            local lightClass = FindObject("/Script/Engine.PointLight")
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
            local captureClass = FindObject("/Script/Engine.SceneCapture2D")
            depthRendering = FindObject("/Script/Engine.Default__KismetRenderingLibrary")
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
            for _, object in ipairs(FindObjects(class) or {}) do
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
        Delay(math.floor(warmup * 1000 + 0.5), function()
            RunOnGameThread(function()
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
                Delay(scale > 1 and 3500 or 600, function()
                    RunOnGameThread(function()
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
    Repeat(250, function()
        if generation ~= cameraTraceGeneration or remaining <= 0 then return true end
        remaining = remaining - 1
        RunOnGameThread(function()
            if generation ~= cameraTraceGeneration then return end
            local controller = GetPlayerController()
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
        Delay(30000, function()
            RunOnGameThread(function()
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
    local controller = GetPlayerController()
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
        for _, actor in ipairs(FindObjects(class) or {}) do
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
        local instances = FindObjects(class) or {}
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
        for _, object in ipairs(FindObjects(class) or {}) do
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
        for _, object in ipairs(FindObjects(class) or {}) do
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
    local map = FindObject(path)
    if not valid(map) then map = loadObjectFromPackage(path) end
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
    local controller = GetPlayerController()
    assert(valid(controller), "No title-screen controller")
    local path = "/Game/Level/Game/Field/0001-WORLD/Layout/Lighting/Mount/0001-WORLD_GoldSky_Night"
    local gameplay = FindObject("/Script/Engine.Default__GameplayStatics")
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
    for _, item in ipairs(FindObjects("PostProcessVolume") or {}) do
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
    local struct = FindObject("/Script/Engine.PostProcessSettings")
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
    for _, item in ipairs(FindObjects("TextureCube") or {}) do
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
    for _, component in ipairs(FindObjects("SkeletalMeshComponent") or {}) do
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
    for _, candidate in ipairs(FindObjects("SkeletalMeshComponent") or {}) do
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
        local poseClass = FindObject("/Script/Engine.PoseableMeshComponent")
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
        for _, component in ipairs(FindObjects("SkeletalMeshComponent") or {}) do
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
        local asset = valid(player.GetSequence) and player:GetSequence() or player.Sequence
        return asset and valid(asset) and asset:GetFullName() or player:GetFullName()
    end

    local function playingSequences(includePaused)
        local candidates = {}
        for _, player in ipairs(FindObjects("LevelSequencePlayer") or {}) do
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

    local function jumpToFrame(player, target)
        if valid(player.JumpToFrame) then
            player:JumpToFrame({FrameNumber = {Value = target}, SubFrame = 0})
        else
            assert(valid(player.SetPlaybackPosition), "Sequence jump unavailable")
            player:SetPlaybackPosition({
                Frame = {FrameNumber = {Value = target}, SubFrame = 0},
                PositionType = 0, UpdateMethod = 1, -- Frame, Jump
            })
        end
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
        jumpToFrame(sequence, target)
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
        for _, asset in ipairs(FindObjects("SkeletalMesh") or {}) do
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
                "full_cutscenes_v7",
                "startup_portraits_v1",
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
        for _, asset in ipairs(FindObjects("AnimSequence") or {}) do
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
        local asset = FindObject(args[1])
        if not valid(asset) then asset = loadObjectFromPackage(args[1]) end
        assert(asset:IsA(FindObject("/Script/LevelSequence.LevelSequence")), "Expected a LevelSequence")
        local owner = args[1]:match("^(.+)%.")
        local function read(get)
            local ok, value = pcall(get)
            return ok and tostring(value) or "unavailable"
        end
        print(prefix .. "Tick resolution " .. read(function() return asset.MovieScene.TickResolution.Numerator end)
            .. "/" .. read(function() return asset.MovieScene.TickResolution.Denominator end) .. "\n")
        local output = {}
        local found, inSequence = 0, 0
        for _, section in ipairs(FindObjects("MovieSceneSkeletalAnimationSection") or {}) do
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

    local function updateStudioPose(face)
        face = face or studioFace
        assert(face and face.pose, "Combined preview is unavailable")
        ApplyCombinedPose(face.pose)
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
                local class = FindObject("/Script/Engine.SpotLight")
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
        local attachment = preview:AddComponentByClass(FindObject("/Script/Engine.SkeletalMeshComponent"), false, {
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
        local clock = FindObject("/Script/Engine.Default__GameplayStatics")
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
            local class = FindObject("/Script/KBDRt.SQEX_KBD_Component")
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
            bones[#bones + 1] = {name = name, facial = facial}
        end
        assert(facialCount > 1, "No facial bones were found below the facial root")
        print(prefix .. string.format("Identified %d facial bones for the combined preview\n", facialCount))
        local actor = preview:GetWorld():SpawnActor(FindObject("/Script/Engine.SkeletalMeshActor"),
            preview:K2_GetActorLocation(), preview:K2_GetActorRotation())
        assert(valid(actor), "Could not create facial animation source")
        local component = actor.SkeletalMeshComponent
        studioFace = {actor = actor, component = component, animation = animation}
        actor:SetActorEnableCollision(false)
        actor:SetActorHiddenInGame(true)
        component:SetSkeletalMesh(mesh, true)
        component:SetForcedLOD(1)
        component.VisibilityBasedAnimTickOption = 0
        component.bEnableUpdateRateOptimizations = false
        component:PlayAnimation(animation, false)
        component:SetPlayRate(0)

        local output = preview:AddComponentByClass(FindObject("/Script/Engine.PoseableMeshComponent"), false, {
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
        studioFace.pose = PrepareCombinedPose(body, component, output, body:GetParentBone(faceRoot), bones)
    end

    local scrubSession, pollStudioScrub
    local function startStudioUpdates()
        local view = studioCamera
        local body = preview.SkeletalMeshComponent
        local clock = FindObject("/Script/Engine.Default__GameplayStatics")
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
            -- The engine can invoke the timer several times per frame.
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
        local function fallback()
            if studioCamera ~= view or not valid(world) or not valid(body) then return end
            if not view.lastNativeFrame or clock:GetRealTimeSeconds(world) - view.lastNativeFrame > .25 then
                frame()
            end
            local idle = view.framesAtPosition and view.framesAtPosition >= 2
                and not view.physicsEnabled and not view.physicsPending and body:GetPlayRate() == 0
            Delay(view.lastNativeFrame and 60 or (idle and 24 or 1),
                function() RunOnGameThread(fallback) end)
        end
        local system = FindObject("/Script/Engine.Default__KismetSystemLibrary")
        if not portraitBatch and valid(system) and valid(system.K2_SetTimer) then
            -- Unreal invokes the timer on our preview actor after the physics tick.
            local frameActor = preview
            local started, reason = pcall(function()
                RegisterAfterPhysics(frameActor, function()
                    if studioCamera == view and view.frameUpdate then
                        view.lastNativeFrame = clock:GetRealTimeSeconds(world)
                        view.frameUpdate()
                    end
                end)
                system:K2_SetTimer(frameActor, "ForceNetUpdate", 1 / 240, true, 0, 0)
            end)
            if started then
                view.stopFrameTimer = function()
                    view.frameUpdate = nil
                    ClearAfterPhysics()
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
                ClearAfterPhysics()
                print(prefix .. "Studio frame timer unavailable: " .. tostring(reason) .. "\n")
            end
        end
        Delay(33, function() RunOnGameThread(fallback) end)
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
            Delay(30000, function()
                RunOnGameThread(function()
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
        local controller = GetPlayerController()
        local clock = FindObject("/Script/Engine.Default__GameplayStatics")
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
            Delay(20, function() RunOnGameThread(tick) end)
        end
        Delay(20, function() RunOnGameThread(tick) end)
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

    local cinema = {}
    for _, action in ipairs({"play", "pause", "seek", "status"}) do
        studioActions[action] = function(value, live)
            if cinema.session then return cinema.control(action, value, live) end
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
        local controller = GetPlayerController()
        local leader = valid(controller) and controller.Pawn
        if inWorld(leader) then party[leader:GetAddress()] = leader end

        local weapons = {}
        for _, component in ipairs(FindObjects("SkeletalMeshComponent") or {}) do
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
        for _, actor in ipairs(FindObjects("Actor") or {}) do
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
            Delay(120, function()
                RunOnGameThread(function()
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
            GenerateMappings()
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
            local controller = GetPlayerController()
            assert(valid(controller) and valid(controller.PlayerCameraManager), "Portrait stage camera unavailable")
            portraitStageAnchor = valid(controller.Pawn) and controller.Pawn
                or controller.PlayerCameraManager.ViewTarget.Target
        end
        portraitBatch = true
        local result
        if id == "reference" then
            result = studioActions.load(mesh, nil, nil, true)
        else
            local ok, savedResult = pcall(studioActions.saved_pose, mesh, id, false, freeze)
            if ok then
                result = savedResult
            elseif tostring(savedResult):find("This pose does not match enough bones", 1, true) then
                studioActions.load(mesh, nil, nil, true)
                result = {"reference_fallback"}
            else
                error(savedResult, 0)
            end
        end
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
                if valid(parked.pose) then
                    if parked.face then updateStudioPose(parked.face) end
                    return portraitHeading(parked.pose, "face_chest", true)
                end
                return portraitHeading(component, "face_chest", true)
            end
            local function sample()
                RunOnGameThread(function()
                    if parkedPreviews[slot] ~= parked or not valid(parked.actor) then return end
                    if not parked.oriented then
                        local turn = orientPortraitActor(parked.actor, stagedHeading())
                        if not turn then
                            attempts = attempts + 1
                            if attempts < 12 then Delay(125, sample) end
                            return
                        end
                        if math.abs(turn) > 2 then
                            attempts = attempts + 1
                            if attempts < 12 then Delay(50, sample) end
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
                            Delay(125, sample)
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
                            Delay(25, sample)
                            return
                        end
                        parked.ready = true
                    else
                        Delay(125, sample)
                    end
                end)
            end
            Delay(250, sample)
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
        Delay(150, function()
            RunOnGameThread(function()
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
        local controller = GetPlayerController()
        local manager = controller.PlayerCameraManager
        local current = manager.ViewTarget.Target
        assert(valid(current) and current:GetFullName() == studioCamera.actor:GetFullName(),
            "The preview camera is not active in Rebirth")
        local world = preview:GetWorld()
        local captureClass = FindObject("/Script/Engine.SceneCapture2D")
        local rendering = FindObject("/Script/Engine.Default__KismetRenderingLibrary")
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
        local captureClass = FindObject("/Script/Engine.SceneCapture2D")
        local rendering = FindObject("/Script/Engine.Default__KismetRenderingLibrary")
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
                local clock = FindObject("/Script/Engine.Default__GameplayStatics")
                local deadline = clock:GetRealTimeSeconds(world) + 30
                local function wait()
                    RunOnGameThread(function()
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
                            Delay(25, wait)
                        end
                    end)
                end
                Delay(25, wait)
                return
            end
            Delay(1000, function()
                RunOnGameThread(function()
                    local exported, reason = pcall(function()
                        exportDepth("")
                        if silhouette then
                            assert(valid(mesh), "The preview mesh was removed")
                            hideSilhouette()
                            capture:CaptureScene()
                        end
                    end)
                    if exported and silhouette then
                        Delay(1000, function()
                            RunOnGameThread(function()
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
        local settingsClass = FindObject("/Script/Engine.Default__GameUserSettings")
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
    studioActions.portrait_startup_ready = function()
        local controller = GetPlayerController()
        if not valid(controller) then return {"waiting"} end
        local world = controller:GetWorld()
        if not valid(world) then return {"waiting"} end
        -- A pawn can exist while the title map still shows the opening prompt.
        if not world:GetFullName():find("/Game/Level/Game/EndGame.EndGame", 1, true)
            and valid(controller.Pawn) then
            return {"ready"}
        end
        for _, widget in ipairs(FindObjects("Startmenu_00_C") or {}) do
            if valid(widget) and widget:GetFullName():find(":BP_EndGameInstance_C_", 1, true) then
                local visibility = widget:GetVisibility()
                if visibility ~= 1 and visibility ~= 2 and widget.RenderOpacity > 0 then
                    return {"ready"}
                end
            end
        end
        return {"waiting"}
    end
    local function hideTitleMenu(state)
        -- The title options are separate UMG objects owned by the game instance.
        -- Restrict changes to live instances, including the button effects in their widget trees.
        for _, class in ipairs(titleClasses) do
            for _, widget in ipairs(FindObjects(class) or {}) do
                if valid(widget) and widget:GetFullName():find(":BP_EndGameInstance_C_", 1, true) then
                    hideWidget(state, widget, 1, true)
                end
            end
        end
    end

    -- Some flashbacks reuse the field's fixtures in a different version of
    -- the room. Require matching fixtures, then include point lights whose
    -- attenuation spheres reach the set, including lights between fixtures.
    -- All changes are confined to the temporary copy of the field light map.
    local function stageRoomLights(session, parent, private)
        local fixtures, candidates, points = {}, {}, {}
        local lo, hi = {}, {}
        local axes = {"X","Y","Z"}
        local function key(p)
            return string.format("%.0f/%.0f/%.0f", p.X, p.Y, p.Z)
        end
        for _, actor in ipairs(FindObjects("Actor") or {}) do
            if valid(actor) then
                local class, path = actor:GetFullName():match("^(%S+) (/Game/.-)_LevelInstance_%d+%.")
                if path and private[path] and actor:GetWorld() == session.world then
                    if class == "EndEnvironmentStaticMeshActor" then
                        local p = actor:K2_GetActorLocation()
                        if path == parent then candidates[key(p)] = true
                        elseif path:find("/Layout/Cut/",1,true) then
                            if path:match("_Light$") then fixtures[key(p)] = true end
                            for _, axis in ipairs(axes) do
                                lo[axis] = math.min(lo[axis] or p[axis], p[axis])
                                hi[axis] = math.max(hi[axis] or p[axis], p[axis])
                            end
                        end
                    end
                    if path == parent then
                        if class == "PointLight" then table.insert(points, actor) end
                        if class == "PostProcessVolume" then actor.bEnabled = false end
                        if not actor.bHidden then actor:SetActorHiddenInGame(true) end
                    end
                end
            end
        end
        local matched = 0
        for k in pairs(candidates) do
            if fixtures[k] then matched = matched + 1 end
        end
        local count = 0
        for _, actor in ipairs(points) do
            if matched == 0 then break end
            local p = actor:K2_GetActorLocation()
            local component = actor.PointLightComponent
            if not valid(component) then component = actor.LightComponent end
            local radius = valid(component) and component.AttenuationRadius
            local distance = 0
            for _, axis in ipairs(axes) do
                distance = distance + math.max(0,lo[axis]-p[axis],p[axis]-hi[axis])^2
            end
            if radius and distance <= radius^2 then
                actor:SetActorHiddenInGame(false)
                count = count + 1
            end
        end
        print(prefix.."Matched "..matched.." room fixtures and "..count.." field point lights\n")
        private[parent] = nil
    end

    -- Invisible walls are hidden meshes too, and the game never shows them.
    local function invisibleWall(actor)
        local component = actor.StaticMeshComponent
        if not valid(component) then return false end
        local mesh = component.StaticMesh
        return valid(mesh) and mesh:GetFullName():find("/Environment/Collision/", 1, true) ~= nil
    end

    local function stageScenery(session)
        local private, field = {}, {}
        local parent
        for _, instance in ipairs(session.instances or {}) do
            if instance.field then field[instance.name] = true end
            if session.plan.ambient and instance.name:match("[^/]+$") == session.plan.location .. "_Light" then
                parent = instance.name
            end
            if instance.name:find("/Layout/Cut/", 1, true)
                or instance.name:find("/0001-WORLD/Layout/Lighting/", 1, true)
                or instance.name:find("_TimeSet_", 1, true)
                or instance.name:match("_Terrain_Strip$") and not session.offshore and not instance.field
                or instance.name:match("_Light$") and not instance.field
                or instance.name == session.sea then private[instance.name] = true end
        end
        if not next(private) and not next(field) then return end
        if parent then stageRoomLights(session, parent, private) end
        -- Cut maps can ship hidden until their original field script runs.
        -- Initialize temporary maps once. Later visibility keys belong to the sequence.
        for _, class in ipairs({"MassiveEnvironmentActor", "StaticMeshActor", "DirectionalLight",
            "SkyLight", "PointLight", "SpotLight", "RectLight", "ExponentialHeightFog",
            "SphereReflectionCapture", "BoxReflectionCapture", "PrecomputedLightEnvironmentActor",
            "PrecomputedBrightnessEnvironmentActor", "VolumetricFogInjectionVolumeActor", "OceanActor"}) do
            for _, actor in ipairs(FindObjects(class) or {}) do
                if valid(actor) and (actor.bHidden or session.plan.ambient) then
                    local path = actor:GetFullName():match(" (/Game/.-)_LevelInstance_%d+%.")
                    -- Terrain ships hidden and the game's own loader shows it.
                    -- Other hidden actors in a field map are meant to be hidden.
                    if class == "MassiveEnvironmentActor" and field[path] and actor.bHidden
                        and actor:GetWorld() == session.world then
                        actor:SetActorHiddenInGame(false)
                    end
                    -- An offshore set decides when its own ocean appears.
                    if private[path] and (class ~= "OceanActor" or path == session.sea)
                        and actor:GetWorld() == session.world then
                        local hidden = session.plan.ambient == true and path:find("/0001-WORLD/Layout/Lighting/",1,true) ~= nil
                            and class ~= "SphereReflectionCapture" and class ~= "BoxReflectionCapture"
                        if actor.bHidden ~= hidden and not (class == "StaticMeshActor" and actor.bHidden and invisibleWall(actor)) then
                            actor:SetActorHiddenInGame(hidden)
                        end
                    end
                end
            end
        end
    end

    -- Where baked lights overlap, the one registered first wins, and maps finish
    -- loading in any order. Register the location's main light, then its
    -- surroundings, then the smaller areas inside it. An indoor boss arena needs
    -- those smaller areas before the daylight around the location.
    function cinema.orderBakedLights(session)
        local location, owned = session.plan.location, session.ownedLayers or {}
        local lights, arena = {}, false
        for map in pairs(owned) do
            arena = arena or map:find(location .. "_Boss_TimeSet_", 1, true) == 1
        end
        for _, actor in ipairs(FindObjects("PrecomputedLightEnvironmentActor") or {}) do
            if valid(actor) and not actor.bHidden and actor:GetWorld() == session.world then
                local name = actor:GetFullName()
                local map = (name:match("/Layout/.-([^/%.]+)%.") or ""):gsub("_LevelInstance_%d+$", "")
                if owned[map] and map:find("_TimeSet_", 1, true) then
                    local rank = map:find(location .. "_TimeSet_", 1, true) == 1 and 1
                        or map:find(location, 1, true) == 1 and (arena and 2 or 3) or (arena and 3 or 2)
                    table.insert(lights, {actor=actor, rank=rank, name=map .. name:match("[^%.]+$")})
                end
            end
        end
        if #lights < 2 then return end
        table.sort(lights, function(a, b)
            if a.rank ~= b.rank then return a.rank < b.rank end
            return a.name < b.name
        end)
        for _, light in ipairs(lights) do light.actor:SetActorHiddenInGame(true) end
        for _, light in ipairs(lights) do light.actor:SetActorHiddenInGame(false) end
    end

    -- Mainland props, particles, and loose debris render independently of
    -- terrain. Only suppress scenery in unrelated field packages.
    local function foreignScenery(name, session)
        local class, region, folder, layer = name:match("^(%S+) /Game/Level/Game/Field/([^/]+)/([^/]+)/([^/%.]+)%.")
        layer = layer and layer:gsub("_LevelInstance_%d+$","")
        if not layer or region == session.plan.location or session.ownedLayers[layer] then return false end
        local prop = class:match("^P_.+_Physics_C$") or class:match("^BG%d.*_C$")
        if folder == "GridPhys" then
            return layer:match("_GridPhys_%d+$") and prop
        end
        if folder ~= "Layout" then return false end
        if layer:match("_Effect$") then
            return class == "EndNiagaraActor" or class == "NiagaraActor" or class == "Emitter"
        end
        local mesh = class == "EndEnvironmentStaticMeshActor" or class == "StaticMeshActor" or class == "PrefabStaticMeshActor"
        if layer:match("_Gimmick$") then
            return mesh or class == "EndEnvironmentSkeletalMeshActor" or class == "SkeletalMeshActor"
                or prop or class:match("^Sample.+_C$") or class == "EndFieldActionActorDoor"
        end
        return mesh and (layer:match("_Terrain_Strip$") or layer:match("_Light$") or layer:find("_TimeSet_",1,true))
    end

    local function distanceSquared(a, b)
        return (a.X-b.X)^2 + (a.Y-b.Y)^2 + (a.Z-b.Z)^2
    end

    -- Snapshot residents before the sequence spawns its own crowd. Their
    -- persistent world package has no region, so use the saved field origin.
    local function offshoreScenery(session)
        local scenery, residents = {}, {}
        local origin = session.pawn and session.party[session.pawn:GetAddress()]
        for _, actor in ipairs(FindObjects("Actor") or {}) do
            if valid(actor) then
                local name = actor:GetFullName()
                local stem = name:match("^EndEnvironmentStaticMeshActor .-/FarLand/([^/%.]+_Terrain)_FarLand%.")
                if (stem and not session.ownedTerrain[stem]) or foreignScenery(name, session) then
                    if actor:GetWorld() == session.world and (stem or not actor.bHidden) then
                        table.insert(scenery, {actor=actor, hidden=actor.bHidden, terrain=stem ~= nil})
                    end
                elseif origin then
                    local kind = name:match("^(%u%u)%d%d%d%d_%S+_C /Game/Level/Game/EndGame%.EndGame")
                    if kind and (kind:sub(1,1) == "M" or kind == "FA" or kind == "NP" or kind == "VE")
                        and not actor.bHidden and actor:GetWorld() == session.world then
                        local at = actor:K2_GetActorLocation()
                        if distanceSquared(at, origin.at) < 50000^2 then
                            table.insert(residents, {actor=actor, at=at})
                        end
                    end
                end
            end
        end
        session.scenery, session.residents = scenery, residents
    end

    -- A global UObject scan stalls the game thread during camera cuts. Query
    -- the world's actor class list so late streams are still picked up.
    local function terrainActors(state, controller)
        if not state.terrainClass then
            state.terrainClass = FindClass("MassiveEnvironmentActor")
            state.gameplay = FindObject("/Script/Engine.Default__GameplayStatics")
        end
        local actors = {}
        if valid(state.terrainClass) and valid(state.gameplay) then
            state.gameplay:GetAllActorsOfClass(controller, state.terrainClass, actors)
        end
        return actors
    end

    -- Field beacons belong to the persistent world's settings, independently
    -- of the tower meshes. Keep sequence effects and hidden components intact.
    local function fieldBeacons(session)
        local entries = {}
        for _, component in ipairs(FindObjects("NiagaraComponent") or {}) do
            if valid(component) and component.bVisible and not component.bHiddenInGame
                and valid(component.Asset) and component.Asset:GetFullName():find(
                    "/Game/Effect/Resident/Particle/Common/FX_R_Common_Tower_", 1, true) then
                local owner = component:GetOwner()
                if valid(owner) and owner:GetWorld() == session.world
                    and owner:GetFullName():match("^WorldSettings .+:PersistentLevel%.") then
                    table.insert(entries, {component=component, asset=component.Asset})
                end
            end
        end
        return entries
    end

    local function isolateTerrain(state, session, controller)
        if not session or not (session.player or session.offshore) or not session.ownedTerrain or not next(session.ownedTerrain)
            or not valid(controller) or not valid(controller.PlayerCameraManager) then return end
        local camera = controller.PlayerCameraManager:GetCameraLocation()
        local last = state.lastCamera
        -- Offshore scenery is isolated for the whole shot. Only a substantial
        -- relocation needs another streaming pass there.
        local radius = session.offshore and 50000 or 10000
        if not last or distanceSquared(camera, last) > radius^2 then
            state.lastCamera = camera
            state.streamTicks = 0
        end
        -- The engine may load another region after the camera cut. Check again
        -- as streaming settles without enumerating the world on every frame.
        state.streamTicks = state.streamTicks + 1
        local tick = state.streamTicks
        if tick ~= 1 and tick ~= 3 and tick ~= 7 and tick ~= 15 then return end
        -- Offshore sets reuse coordinates beneath the mainland. Its low-detail
        -- meshes can cast shadows even when the full terrain is hidden.
        state.distant = session.scenery
        state.residents = session.residents
        for _, entry in ipairs(tick == 1 and state.residents or {}) do
            local actor = entry.actor
            -- Stage the field crowd before the player advances to its first
            -- camera. Avoid hundreds of reflected calls on that first cut.
            local remote = not session.player or distanceSquared(entry.at, camera) > 100000^2
            if remote ~= (entry.suspended == true) and valid(actor) then
                if session.player then remote = distanceSquared(actor:K2_GetActorLocation(), camera) > 100000^2 end
                if remote and not actor.bHidden then
                    actor:SetActorHiddenInGame(true)
                    entry.suspended = true
                elseif not remote and entry.suspended then
                    actor:SetActorHiddenInGame(false)
                    entry.suspended = false
                end
            end
        end
        for _, entry in ipairs(state.distant or {}) do
            if (entry.terrain or not state.propsHidden) and valid(entry.actor) and not entry.actor.bHidden then
                entry.actor:SetActorHiddenInGame(true)
            end
        end
        state.propsHidden = true
        for _, actor in ipairs(terrainActors(state, controller)) do
            if valid(actor) and not actor.bHidden then
                state.terrainInfo = state.terrainInfo or {}
                local key = actor:GetAddress()
                local info = state.terrainInfo[key]
                if not info or info.actor ~= actor or not valid(info.actor) then
                    local base, stem = actor:GetFullName():match(" (/Game/Level/Game/Field/[^/]+/Layout/)([^/%.]+_Terrain)_Strip%.")
                    info = {actor=actor, base=base, stem=stem}
                    state.terrainInfo[key] = info
                end
                local base, stem = info.base, info.stem
                if session.offshore and stem and not session.ownedTerrain[stem] then
                    table.insert(state.sky, actor)
                    actor:SetActorHiddenInGame(true)
                elseif stem and not session.ownedTerrain[stem] then
                    -- The main terrain renderer reports zero bounds. Its distant
                    -- mesh carries the actual bounds even when hidden.
                    if not valid(info.proxy) then
                        local far = stem .. "_FarLand"
                        local proxy = FindObject(base .. "FarLand/" .. far .. "." .. far .. ":PersistentLevel." .. far)
                        if valid(proxy) and proxy:GetWorld() == session.world then
                            info.proxy = proxy
                            info.p, info.e = {X=0,Y=0,Z=0}, {X=0,Y=0,Z=0}
                            proxy:GetActorBounds(false, info.p, info.e, false)
                        end
                    end
                    if valid(info.proxy) then
                        local p, e = info.p, info.e
                        if math.abs(camera.X-p.X) <= e.X and math.abs(camera.Y-p.Y) <= e.Y
                            and math.abs(camera.Z-p.Z) <= e.Z then
                            table.insert(state.sky, actor)
                            actor:SetActorHiddenInGame(true)
                            print(prefix .. "Suspended overlapping terrain " .. stem .. "\n")
                        end
                    end
                end
            end
        end
    end

    -- Rebirth can switch field skies after the camera moves. Leave the
    -- sequence's own lights, lens tracks, and active lighting scenario alone.
    local function isolateFieldLighting(state, session, controller)
        local plan = session and session.plan
        if not plan then return end
        local sky = plan.extra:match("(0001%-WORLD_[^,/]+)")
        local room = plan.mode == "interior" or plan.mode == "arena" and plan.extra:find("_Light",1,true)
        if not (sky or room or plan.extra:find("Sky_Gimmick",1,true) or plan.extra:find("_TimeSet_Night",1,true)) then return end
        if not state.lightingClasses then
            state.lightingClasses = {}
            state.lightingApi = FindObject("/Script/Engine.Default__GameplayStatics")
            state.volumes = {}
            for _, name in ipairs({"DirectionalLight","SkyLight","ExponentialHeightFog","SphereReflectionCapture",
                "BoxReflectionCapture","PostProcessVolume"}) do
                local class = FindClass(name)
                if valid(class) then state.lightingClasses[name] = class end
            end
        end
        if not valid(state.lightingApi) then return end
        for class, kind in pairs(state.lightingClasses) do
            local actors = {}
            state.lightingApi:GetAllActorsOfClass(controller, kind, actors)
            for _, actor in ipairs(actors) do
                if valid(actor) and (class == "PostProcessVolume" and actor.bEnabled or class ~= "PostProcessVolume" and not actor.bHidden) then
                    local name = actor:GetFullName()
                    local selected = sky and name:find(sky,1,true)
                    if plan.ambient then
                        selected = (not sky or selected) and (class == "SphereReflectionCapture" or class == "BoxReflectionCapture")
                    end
                    if name:find("/0001-WORLD/Layout/Lighting/", 1, true) and not selected then
                        if class == "PostProcessVolume" then
                            table.insert(state.volumes, actor)
                            actor.bEnabled = false
                        else
                            table.insert(state.sky, actor)
                            actor:SetActorHiddenInGame(true)
                        end
                        print(prefix .. "Suspended " .. name .. "\n")
                    end
                end
            end
        end
    end

    local function hideGameUi(state, controller)
        if state.cinematic and not state.sky then
            state.sky = {}
            local session = cinema.session
            state.beacons = session and session.beacons
            for _, entry in ipairs(state.beacons or {}) do
                local component = entry.component
                if valid(component) and component.Asset == entry.asset and component.bVisible then
                    component:SetVisibility(false, false)
                    entry.suspended = true
                end
            end
        end
        if state.cinematic then
            isolateFieldLighting(state, cinema.session, controller)
        end
        if state.cinematic then isolateTerrain(state, cinema.session, controller) end
        if state.cinematic and not state.menu and valid(controller) then
            local menu = FindObject("/Script/EndGame.Default__EndMenuAPI")
            if valid(menu) and valid(menu.HideFieldMenu) and valid(menu.ShowFieldMenu)
                and valid(menu.BPHideNavimap) and valid(menu.BPShowNavimap) then
                state.menu, state.controller = menu, controller
                if controller.bShowMouseCursor then
                    controller.bShowMouseCursor = false
                    state.cursor = true
                end
                menu:HideFieldMenu()
                menu:BPHideNavimap()
                local session = cinema.session
                if session and session.key and CinematicRequest(session.key, "hideMarkers") == 1 then
                    state.markerKey, state.markerWorld = session.key, session.world
                end
                print(prefix .. "Hid field menu and navigation map\n")
            end
        end
        local hud = valid(controller) and controller.MyHUD
        if valid(hud) and hud.bShowHUD == true then
            state.huds[hud:GetAddress()] = hud
            hud.bShowHUD = false
        end
        -- Catalog playback starts in gameplay. Title widget searches traverse every
        -- loaded object and can stall the game thread for hundreds of milliseconds.
        if state.cinematic then return end
        hideTitleMenu(state)
        local widgetLibrary = FindObject("/Script/UMG.Default__WidgetBlueprintLibrary")
        local widgetClass = FindObject("/Script/UMG.UserWidget")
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
        for _, entry in ipairs(state.beacons or {}) do
            local component = entry.component
            if entry.suspended and valid(component) and component.Asset == entry.asset then
                component:SetVisibility(true, false)
            end
        end
        for _, entry in ipairs(state.residents or {}) do
            if entry.suspended and valid(entry.actor) then entry.actor:SetActorHiddenInGame(false) end
        end
        for _, entry in ipairs(state.distant or {}) do
            if not entry.hidden and valid(entry.actor) then entry.actor:SetActorHiddenInGame(false) end
        end
        for _, volume in ipairs(state.volumes or {}) do
            if valid(volume) then volume.bEnabled = true end
        end
        if state.markerKey and valid(state.controller) and state.controller:GetWorld() == state.markerWorld then
            CinematicRequest(state.markerKey, "showMarkers")
        end
        for _, actor in ipairs(state.sky or {}) do
            if valid(actor) then actor:SetActorHiddenInGame(false) end
        end
        if valid(state.menu) and valid(state.controller) then
            if state.cursor then state.controller.bShowMouseCursor = true end
            state.menu:ShowFieldMenu(state.controller)
            state.menu:BPShowNavimap(state.controller)
        end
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
    local function setPreviewUi(mode, titleOnly, cinematic)
        assert(mode == "hide" or mode == "show", "Choose hide or show for the game UI")
        if mode == "show" or (liveGameUi and liveGameUi.titleOnly ~= titleOnly) then
            local state = liveGameUi
            liveGameUi = nil
            if state then restoreGameUi(state) end
        end
        if mode == "show" then return {mode} end
        if not liveGameUi then
            local state = {huds = {}, widgets = {}, expires = os.time() + 15, titleOnly = titleOnly}
            state.cinematic = cinematic
            local function refresh()
                if liveGameUi ~= state then return end
                local session = cinema.session
                if state.cinematic and session and valid(session.player)
                    and (session.player:IsPlaying() or session.player:IsPaused()) then
                    state.expires = os.time() + 15
                end
                if os.time() >= state.expires then
                    liveGameUi = nil
                    restoreGameUi(state)
                    return
                end
                local ok, failure
                if state.titleOnly then
                    ok, failure = pcall(hideTitleMenu, state)
                else
                    ok, failure = pcall(hideGameUi, state, state.controller or GetPlayerController())
                end
                if not ok then
                    liveGameUi = nil
                    restoreGameUi(state)
                    error(failure, 0)
                end
                Delay(250, function()
                    RunOnGameThread(function()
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
            cinema.release,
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

    -- Full cutscenes use a game sequence player. Never send character preview
    -- commands or a compacted character timeline to this player.
    do
        -- Rebirth's event system owns the actors, camera, field, and script
        -- state. A bare LevelSequence can advance without any of those bindings.
        local function findCinematic(session)
            local controller = GetPlayerController()
            if not valid(controller) then return end
            local world = controller:GetWorld()
            if not valid(world) then return end
            local match, scene
            for _, player in ipairs(playingSequences(true)) do
                local name = sequenceName(player)
                local id = name:match("(EV_[%w]+_%d+)")
                local owner = player:GetWorld()
                if valid(owner) and owner == world
                    and (name:find("/Cut/Game/", 1, true)
                        or player:GetFullName():find("EndCinemaSequencePlayer", 1, true))
                    and (session.target == "current" or id == session.target) then
                    if match then return nil, "multiple" end
                    match, scene = player, id
                end
            end
            return match, scene
        end

        local plans, groups
        local function stagingPlan(target)
            if not plans then
                local file = assert(io.open(poseDirectory .. "/cutscene-levels.tsv", "r"))
                local scenes, layers, places = {}, {}, {}
                for line in file:lines() do
                    local group, names = line:match("^@(%d+)%s+(%S+)")
                    if group then layers[group] = names end
                    local folder, members = line:match("^(/Game/%S+)%s+(%S+)")
                    for name in (members or ""):gmatch("[^,]+") do places[name] = folder .. "/" .. name end
                    local id, bank, location, index, extra = line:match("^(EV_%w+_%d+)%s+(%S+)%s+(%S+)%s+(%d+)%s+(%S+)")
                    if id then scenes[id] = {bank=bank, location=location, group=index, extra=extra} end
                end
                file:close()
                local dependencies = assert(io.open(poseDirectory .. "/cutscene-dependencies.tsv", "r"))
                for line in dependencies:lines() do
                    local id, mode, packages = line:match("^(EV_%w+_%d+)%s+(%w+)%s+(%S+)")
                    if id then
                        local plan = assert(scenes[id], "Uncatalogued dependency " .. id)
                        plan.ambient = mode == "ambient"
                        if plan.ambient then mode = "interior" end
                        plan.mode = mode
                        if mode == "interior" then
                            plan.group, plan.extra = "0", packages
                        elseif mode == "arena" or mode == "overlay" then
                            plan.extra = plan.extra .. "," .. packages
                        end
                    end
                end
                dependencies:close()
                local attachments = assert(io.open(poseDirectory .. "/cutscene-attachments.tsv", "r"))
                for line in attachments:lines() do
                    if line:sub(1,1) ~= "#" then
                        local id, frame, child, parent, socket, visibility =
                            line:match("^(%S+)%s+(%d+)%s+(%S+)%s+(%S+)%s+(%S+)%s+(%S+)$")
                        local plan = assert(scenes[id], "Invalid cutscene attachment")
                        plan.props = plan.props or {}
                        local keys = plan.props[child]
                        if not keys then
                            keys = {visibility={}}
                            for t, v in visibility:gmatch("(%d+)=([01])") do
                                table.insert(keys.visibility, {frame=tonumber(t), visible=v=="1"})
                            end
                            plan.props[child] = keys
                        end
                        keys[#keys+1] = {frame=tonumber(frame), parent=parent, socket=socket}
                    end
                end
                attachments:close()
                local music = assert(io.open(poseDirectory .. "/cutscene-music.tsv", "r"))
                for line in music:lines() do
                    local id, frame, name, track, section, mode =
                        line:match("^(EV_%w+_%d+)%s+(%d+)%s+(%S+)%s+(%S+)%s+(%S+)%s+(%S+)$")
                    if id then
                        local plan = assert(scenes[id], "Uncatalogued music " .. id)
                        plan.music = plan.music or {}
                        table.insert(plan.music, {frame=tonumber(frame), name=name, track=track ~= "-" and track,
                            section=section ~= "-" and section, mode=mode ~= "-" and mode})
                    end
                end
                music:close()
                local jumps = assert(io.open(poseDirectory .. "/cutscene-jumps.tsv", "r"))
                for line in jumps:lines() do
                    local id, frame, to, other, match, flags =
                        line:match("^(EV_%w+_%d+)%s+(%d+)%s+(%S+)%s+(%S+)%s+(%S+)%s+(%S+)$")
                    if id then
                        local plan = assert(scenes[id], "Uncatalogued jump " .. id)
                        local jump = {frame=tonumber(frame), to=tonumber(to), other=tonumber(other),
                            any=match == "any", flags={}}
                        for name, value in flags:gmatch("([%w_]+)=([01])") do
                            table.insert(jump.flags, {name=name, value=value == "1"})
                        end
                        plan.jumps = plan.jumps or {}
                        table.insert(plan.jumps, jump)
                    end
                end
                jumps:close()
                local fades = assert(io.open(poseDirectory .. "/cutscene-fades.tsv", "r"))
                for line in fades:lines() do
                    local id, frame, from, to, frames, color =
                        line:match("^(EV_%w+_%d+)%s+(%d+)%s+(%S+)%s+(%S+)%s+(%d+)%s+(%a+)$")
                    if id then
                        local plan = assert(scenes[id], "Uncatalogued fade " .. id)
                        plan.fades = plan.fades or {}
                        table.insert(plan.fades, {frame=tonumber(frame), from=tonumber(from), to=tonumber(to),
                            frames=tonumber(frames), shade=color == "white" and 1 or 0})
                    end
                end
                fades:close()
                plans, groups, cinema.folders = scenes, layers, places
            end
            return assert(plans[target], "Missing cutscene staging data for " .. target)
        end

        local function pending(session, ticket)
            return ticket and CinematicRequest(session.key, "pending", nil, nil, ticket) == 1
        end

        local function loadInstance(session, name, at)
            local loader = FindObject("/Script/Engine.Default__LevelStreamingDynamic")
            assert(valid(loader) and valid(loader.LoadLevelInstance), "No dynamic level loader")
            local layer = loader:LoadLevelInstance(session.controller, name,
                at or {X=0,Y=0,Z=0}, {Pitch=0,Yaw=0,Roll=0})
            assert(valid(layer), "Could not load " .. name)
            session.instances = session.instances or {}
            table.insert(session.instances, {name=name, layer=layer})
        end

        -- Each region is built around its own origin, but the ocean and the
        -- volumes that cut it away from dry land use world coordinates.
        local function stageSea(session)
            local plan = session.plan
            local origin = ({
                ["0"] = {-160000, -700000}, -- Open sea, charted with the north
                ["1"] = {400000, 200000},   -- East
                ["2"] = {-630000, 480000},  -- West
                ["3"] = {-160000, -700000}, -- North
            })[plan.location:sub(1,1)]
            -- Leave scenes in the current field alone. Enclosed sets and sets
            -- with a private ocean must not gain a second one.
            if not session.host or not origin or plan.location:sub(1,4) == "0000"
                or plan.mode == "interior" or plan.mode == "arena"
                or session.ownedLayers[plan.location .. "_Sea_Terrain_Strip"] then return end
            session.sea = "/Game/Level/Game/Field/0001-WORLD/Layout/0001-WORLD_Sea"
            loadInstance(session, session.sea, {X=-origin[1], Y=-origin[2], Z=0})
        end

        -- The manifest lists maps kept outside their region's Layout folder.
        function cinema.mapPath(name)
            local region = name:match("^(%d%d%d%d%-%u+)_")
            return cinema.folders[name] or region and "/Game/Level/Game/Field/" .. region .. "/Layout/" .. name
        end

        function cinema.streamingLevel(session, path)
            local api = FindObject("/Script/Engine.Default__GameplayStatics")
            if not valid(api) or not valid(api.GetStreamingLevel) then return nil, false end
            local layer = api:GetStreamingLevel(session.controller, FName(path))
            return valid(layer) and layer or nil, true
        end

        -- Given a short name, Rebirth guesses the folder. A wrong guess still
        -- reports success and the map never appears, so check that each map
        -- joined the world and load the others from their exact path.
        function cinema.mapsArrived(session)
            for i = #session.expected, 1, -1 do
                local path = session.expected[i]
                local layer, known = cinema.streamingLevel(session, path)
                if known and not layer then
                    print(prefix.."Loading "..path.." by its full path\n")
                    loadInstance(session, path)
                    session.instances[#session.instances].field = true
                elseif layer and layer.bShouldBeVisible and not layer:IsLevelVisible() then
                    session.arrival = session.arrival or os.clock()
                    if os.clock() - session.arrival < 10 then
                        session.waiting = path
                        return false
                    end
                    print(prefix.."Still waiting for "..path.."\n")
                end
                table.remove(session.expected, i)
            end
            return true
        end

        local function stream(session, name, required)
            -- Some interior sets have no streaming entry in the current field.
            -- An explicit package path requests an instance owned by this playback.
            if name:sub(1, 6) == "/Game/" then
                local layer, known = cinema.streamingLevel(session, name)
                if CinematicRequest(FName(name:match("[^/]+$")), "loaded") == 1 and (layer or not known) then return end
                loadInstance(session, name)
                return
            end
            local key = FName(name)
            -- Collision has no visible part. Far land stands in for a region
            -- whose terrain is not loaded.
            local path = not required and not name:find("_Terrain_Grid_",1,true)
                and not name:match("_FarLand$") and cinema.mapPath(name)
            if path then table.insert(session.expected, path) end
            if CinematicRequest(key, "loaded") == 1 then return end
            local ticket = CinematicRequest(key, "stream")
            if ticket < 0 then
                print(prefix.."Skipped "..name.."\n")
                if session.skipped then table.insert(session.skipped, name) end
                if required then error("Could not stream " .. name, 0) end
                return
            end
            table.insert(session.levels, key)
            table.insert(session.tickets, ticket)
            session.requests[ticket] = name
        end

        local function stageCast(session)
            local plan = session.plan
            local bank = plan.bank == "Resident" and "0000-COMON" or plan.bank
            local asset = session.target .. "_IDTable"
            local path = "/Game/Cut/Game/" .. bank .. "/" .. session.target .. "/IDTable/" .. asset .. "." .. asset
            local data = loadAsset(path, "DataTable")
            session.castTable, session.cast = data, {}
            local warmed = 0
            local loader = FindObject("/Script/EndGame.Default__EndLevelLoader")
            assert(valid(loader) and valid(loader.FindActorFromWorld), "Missing field actor lookup.")
            local count = CinematicRequest(session.key, "cast", data)
            assert(count >= 0, "Unsupported cinematic cast table (" .. count .. ")")
            -- Large ensembles stream their rigs in batches even after the
            -- cinematic manager reports ready. Budget one short run-in.
            session.crowd = count > 60
            for i = 0, count - 1 do
                local result, original = CinematicRequest(session.key, "cast", data, nil, i)
                assert(result >= 0, "Could not stage cast binding " .. i)
                local actor = result == 1 and loader:FindActorFromWorld(original, 0) or nil
                local needsSpawn = result == 1 and not valid(actor)
                local alias
                -- Moving the possessed party across regions also moves field
                -- streaming. Bind private cast members in the exchanged layout.
                if valid(actor) and actor.GetFullName then
                    local player, variant = actor:GetFullName():match("^(PC%d%d%d%d)_(%d%d)_")
                    if player then
                        local _, spec = CinematicRequest(session.key, "castSpec", data, nil, i)
                        local requested = spec and spec:ToString():match("^"..player.."_(%d%d)_")
                        local party = session.host and session.party and session.party[actor:GetAddress()]
                        if requested and (party or actor ~= session.pawn and requested ~= "00" and requested ~= variant) then
                            needsSpawn = true
                            alias = FName("cut_"..player.."_"..requested.."_rePoser_"..i)
                            if party then party.standIn = true end
                            print(prefix.."Using cinematic cast "..spec:ToString().."\n")
                        end
                    end
                end
                if needsSpawn then
                    assert(CinematicRequest(session.key, "spawnCast", data, original, i, alias) == 1,
                        "Cast changed while preparing " .. session.target)
                    table.insert(session.cast, {index=i, name=original, alias=alias})
                    if alias then
                        session.aliases = session.aliases or {}
                        session.aliases[original:ToString()] = alias
                    end
                    print(prefix .. "Requested cinematic actor " .. original:ToString() .. "\n")
                end
                -- Give the texture streamer a head start during loading. Don't
                -- issue a burst of high-priority requests on the opening frame.
                if not session.probe and not needsSpawn and valid(actor) and warmed < 12
                    and valid(actor.PrestreamTextures) then
                    actor:PrestreamTextures(20, false, 0)
                    warmed = warmed + 1
                end
            end
            print(prefix .. "Staged " .. #session.cast .. " field bindings from " .. count .. " cast rows\n")
        end

        local function releaseCast(session)
            if session.battle then
                local restored = CinematicRequest(session.key, "restoreBattle", nil, session.territory, 1)
                if restored ~= 1 then print(prefix .. "Encounter row changed for " .. session.target .. "\n") end
                session.battle = nil
            end
            if session.cameraMask and session.cameraMask > 0 then
                if valid(session.controller) and session.controller:GetWorld() == session.world then
                    CinematicRequest(session.key, "restoreCamera", nil, session.region, session.cameraMask)
                end
                session.cameraMask = nil
            end
            if valid(session.supplement) then
                CinematicRequest(session.key, "unsupplement", session.supplement, session.region)
                session.supplement = nil
            end
            if not valid(session.castTable) then return end
            for _, entry in ipairs(session.cast) do
                local result = CinematicRequest(session.key, "restoreCast", session.castTable, entry.name, entry.index, entry.alias)
                if result ~= 1 then print(prefix .. "Changed cast row " .. entry.index .. ", leaving it intact\n") end
            end
            session.castTable = nil
        end

        -- A single EndGame world owns the field controller and cinema manager.
        -- Exchange its rendered layout while leaving collision and logic resident.
        local function fieldVisual(path, session)
            local region = path:match("/Field/([^/]+)/Layout/")
            if not region or region == "0000-COMON" then return false end
            local leaf = path:match("([^/]+)$")
            if session.ownedLayers[leaf] or leaf:find("_LevelInstance_",1,true)
                or path:find("/AutoGenCollision/",1,true) or leaf:find("Collision",1,true) then return false end
            if path:find("/Layout/Lighting/",1,true) then
                return session.replaceSky and not leaf:match("_SkySetting$")
            end
            return leaf:match("_Terrain_Strip$") or leaf:match("_Terrain_FarLand$")
                or leaf:match("_Terrain$") or leaf:match("_Light$") or leaf:match("_Emissive$")
                or leaf:match("_Effect$") or leaf:match("_Gimmick$") or leaf:match("_Sea$")
                or leaf:find("_TimeSet_",1,true)
        end

        local function fieldActors(session, restore)
            local actors = {}
            local api = FindObject("/Script/Engine.Default__GameplayStatics")
            api:GetAllActorsOfClass(session.controller, FindClass("Actor"), actors)
            local total, changed = 0, 0
            for _, actor in ipairs(actors) do
                if valid(actor) then
                    local name = actor:GetFullName()
                    local path = name:match("^%S+ (/Game/Level/Game/Field/[^%.]+)%.")
                    if session.paths[path] then
                        if restore then
                            local hidden = session.visibility[name]
                            if hidden ~= nil then
                                total = total + 1
                                if hidden ~= actor.bHidden then
                                    actor:SetActorHiddenInGame(hidden)
                                    changed = changed + 1
                                end
                            end
                        else
                            session.visibility[name] = actor.bHidden
                            total = total + 1
                        end
                    end
                end
            end
            print(prefix.."Field actors "..total.." restored "..changed.."\n")
            return total
        end

        local function exchangeLayout(session)
            -- Events without a replacement layout depend on their current field.
            if session.probe or (session.plan.group == "0" and session.plan.mode ~= "interior") then return end
            local api = FindObject("/Script/Engine.Default__GameplayStatics")
            if not valid(api) or not valid(api.GetStreamingLevel) then return end
            local plan = session.plan
            session.replaceSky = plan.extra:find("0001-WORLD_",1,true) or (plan.mode=="interior" and not plan.ambient)
                or plan.extra:find("Sky_Gimmick",1,true) or plan.extra:find("_TimeSet_Night",1,true)
            session.host, session.paths, session.visibility = {}, {}, {}
            local seen = {}
            for _, level in ipairs(FindObjects("Level") or {}) do
                if valid(level) and level:GetWorld()==session.world then
                    local path = level:GetFullName():match("^Level (/Game/Level/Game/Field/[^%.]+)%.")
                    if path and not seen[path] and fieldVisual(path,session) then
                        seen[path] = true
                        local layer = api:GetStreamingLevel(session.controller, FName(path))
                        if valid(layer) and layer:IsLevelLoaded() and layer:IsLevelVisible() then
                            table.insert(session.host,{path=path,layer=layer})
                            session.paths[path] = true
                        end
                    end
                end
            end
            session.actorCount = fieldActors(session, false)
            for _, entry in ipairs(session.host) do
                entry.layer:SetShouldBeVisible(false)
                entry.layer:SetShouldBeLoaded(false)
            end
            print(prefix.."Exchanging "..#session.host.." field layers for "..session.target.."\n")
        end

        local function layoutReady(session)
            for _, entry in ipairs(session.host or {}) do
                if valid(entry.layer) and entry.layer:IsLevelLoaded() then
                    session.waiting = entry.path
                    return false
                end
            end
            if session.host then print(prefix.."Field layout unloaded: "..#session.host.." layers\n") end
            session.isolated = true
            stageSea(session)
            return true
        end

        local function stage(session)
            if session.staged then return true end
            local key = session.key
            if not session.plan then
                local plan = stagingPlan(session.target)
                session.plan = plan
                session.region = FName(plan.bank)
                if plan.bank ~= "Resident" and CinematicRequest(key, "listed") == 0 then
                    session.needsBank = true
                    stream(session, plan.bank .. "_LP", true)
                end
                -- The playable field also contains travel volumes and quest logic.
                -- Exchange visual sublevels only after resolving the complete destination.
                session.layers, session.ownedTerrain, session.ownedLayers = {}, {}, {}
                local names = assert(groups[plan.group]) .. "," .. plan.extra
                local explicit, queued = {}, {}
                for path in names:gmatch("/Game/[^,]+") do explicit[path:match("[^/]+$")] = true end
                for name in names:gmatch("[^,]+") do
                    session.ownedLayers[name:match("[^/]+$")] = true
                    local stem = name:match("([^/]+_Terrain)_Strip$")
                    if stem then session.ownedTerrain[stem] = true end
                    -- A field stream can report success without creating the
                    -- OceanActor. Give open sea shots a private water surface.
                    -- Night sets and arenas supply their own surface.
                    if name == plan.location .. "_Sea_Terrain_Strip" and not explicit[name]
                        and plan.mode ~= "arena" and not plan.extra:find("_TimeSet_Night", 1, true) then
                        session.offshore = true
                        name = "/Game/Level/Game/Field/" .. plan.location .. "/Layout/" .. name
                    end
                    -- Both the location and an arena can request the same sky.
                    -- Dynamic instances do not appear in the field loader's index.
                    if name ~= "-" and not explicit[name] and not queued[name] then
                        queued[name] = true
                        table.insert(session.layers, name)
                    end
                end
                exchangeLayout(session)
            end
            if not session.isolated and not layoutReady(session) then return false end
            for i = #session.tickets, 1, -1 do
                if pending(session, session.tickets[i]) then
                    session.waiting = session.requests[session.tickets[i]]
                    return false
                end
                session.tickets[i] = nil
            end
            session.waiting = nil
            if session.needsBank then
                local path = "/Game/DataObject/Field/" .. session.plan.bank .. "/"
                for _, label in ipairs({"CutSceneList", "CutSceneListLevel", "CutsceneAssetDataSize", "CutSceneBindActorList"}) do
                    local obj = FindObject(path .. label .. "." .. label)
                    if valid(obj) then
                        local result = CinematicRequest(key, "register", obj, session.region)
                        assert(result >= 0, "Unsupported cutscene data object " .. label)
                        if result == 1 then table.insert(session.tables, obj) end
                    elseif label == "CutSceneList" then return false end
                end
                session.needsBank = false
            end
            -- Bound outstanding requests even for locations split into hundreds of tiles.
            while #session.layers > 0 and #session.tickets < 16 do
                stream(session, table.remove(session.layers), false)
            end
            if #session.tickets > 0 or not cinema.mapsArrived(session) then return false end
            for _, instance in ipairs(session.instances or {}) do
                if not valid(instance.layer) or not instance.layer:IsLevelVisible() then
                    session.waiting = instance.name
                    return false
                end
            end
            if session.needsBank == false and CinematicRequest(key, "listed") == 0 then
                local path = "/Game/DataObject/Field/" .. session.plan.bank .. "/CutSceneList.CutSceneList"
                local obj = FindObject(path)
                assert(valid(obj), "Missing regional cinematic list.")
                assert(session.plan.mode == "supplement", "Missing registered cutscene " .. session.target)
                local result = CinematicRequest(key, "supplement", obj, session.region, nil, FName(session.plan.location))
                assert(result == 1, "Cannot register standalone cutscene (" .. result .. ")")
                session.supplement = obj
                print(prefix .. "Loading unlisted sequence package " .. session.target .. "\n")
            end
            if not session.probe then
                local result, territory = CinematicRequest(key, "stageBattle")
                assert(result >= 0, "Unsupported cinematic encounter record (" .. result .. ")")
                if result == 1 then
                    session.battle, session.territory = true, territory
                    print(prefix .. "Detached encounter " .. (territory and territory:ToString() or "without territory") ..
                        " for " .. session.target .. "\n")
                end
            end
            if CinematicRequest(key, "loaded") == 0 then
                stageCast(session)
                if not session.probe and session.plan.bank ~= "Resident" then
                    session.cameraMask = CinematicRequest(key, "stageCamera", nil, session.region)
                    print(prefix .. "Standalone camera transition mask " .. session.cameraMask .. "\n")
                end
                session.loadTicket = CinematicRequest(key, "load")
                assert(session.loadTicket >= 0, "Rebirth could not load this scene.")
                session.ownsStream = true
            end
            session.staged = true
            print(prefix .. "Staged " .. session.target .. " in " .. session.plan.location ..
                " with " .. (#session.levels + #(session.instances or {})) .. " streamed levels and " ..
                #session.tables .. " regional tables\n")
            return true
        end

        local function rememberParty(session)
            local pawn = session.controller.Pawn
            if not valid(pawn.K2_GetActorLocation) then return end
            local anchor = pawn:K2_GetActorLocation()
            session.party, session.away, session.weapons = {}, {}, {}
            local function remember(actor)
                if not valid(actor) or actor:GetWorld() ~= session.world or not valid(actor.CharacterMovement) then return end
                local at = actor:K2_GetActorLocation()
                -- Members waiting elsewhere in town can still be cast and moved.
                local far = (at.X-anchor.X)^2 + (at.Y-anchor.Y)^2 + (at.Z-anchor.Z)^2 > 5000^2
                local list = far and session.away or session.party
                list[actor:GetAddress()] = {actor=actor, at=at, rotation=actor:K2_GetActorRotation(), hidden=actor.bHidden}
            end
            remember(pawn)
            local weapons = {}
            for _, mesh in ipairs(FindObjects("SkeletalMeshComponent") or {}) do
                if valid(mesh) and valid(mesh.SkeletalMesh) then
                    local asset = mesh.SkeletalMesh:GetFullName()
                    if asset:find("/Game/Character/Player/",1,true) then remember(mesh:GetOwner())
                    elseif asset:find("/Game/Character/Weapon/",1,true) then table.insert(weapons, mesh:GetOwner()) end
                end
            end
            for _, actor in ipairs(weapons) do
                -- Class templates use the same meshes but belong to no world.
                local live = valid(actor) and actor:GetWorld() == session.world
                local holder = live and actor:GetAttachParentActor() or nil
                local key = valid(holder) and holder:GetAddress()
                if key and (session.party[key] or session.away[key]) then
                    local root = actor:K2_GetRootComponent()
                    if valid(root) and valid(root:GetAttachParent()) then
                        table.insert(session.weapons, {actor=actor, root=root, parent=root:GetAttachParent(),
                            socket=root:GetAttachSocketName():ToString(), hidden=actor.bHidden})
                    end
                end
            end
            session.pawn = pawn
            print(prefix .. string.format("Playback origin %.0f %.0f %.0f\n", anchor.X, anchor.Y, anchor.Z))
        end

        local function restorePartyPositions(session)
            if not session.party or session.controller.Pawn ~= session.pawn then return end
            for _, saved in pairs(session.party) do
                local actor, at = saved.actor, saved.at
                if valid(actor) and actor:GetWorld() == session.world then
                    local now = actor:K2_GetActorLocation()
                    if (now.X-at.X)^2 + (now.Y-at.Y)^2 + (now.Z-at.Z)^2 > 5^2 then
                        if valid(actor.CharacterMovement) then actor.CharacterMovement:StopMovementImmediately() end
                        local moved = actor:K2_SetActorLocationAndRotation(at, saved.rotation, false, nil, true)
                        print(prefix .. string.format("Return from %.0f %.0f %.0f (%s)\n", now.X,now.Y,now.Z,tostring(moved)))
                    end
                end
            end
        end

        -- A battle handoff drops every field weapon, and Rebirth only hands them
        -- back to the members it returns itself. Run this once the field is solid.
        function cinema.restoreCompanions(session)
            if not session.started or not session.away then return end
            for _, saved in pairs(session.away) do
                local actor, at = saved.actor, saved.at
                if valid(actor) and actor:GetWorld() == session.world and actor ~= session.controller.Pawn then
                    local now = actor:K2_GetActorLocation()
                    if (now.X-at.X)^2 + (now.Y-at.Y)^2 + (now.Z-at.Z)^2 > 100^2 then
                        if valid(actor.CharacterMovement) then actor.CharacterMovement:StopMovementImmediately() end
                        actor:K2_SetActorLocationAndRotation(at, saved.rotation, false, nil, true)
                        now = actor:K2_GetActorLocation()
                        print(prefix .. string.format("Returned %s to %.0f %.0f %.0f\n",
                            actor:GetFullName():match("[^%.:/]+$") or "member", now.X, now.Y, now.Z))
                    end
                    if actor.bHidden ~= saved.hidden then actor:SetActorHiddenInGame(saved.hidden) end
                end
            end
            for _, saved in ipairs(session.weapons) do
                if valid(saved.actor) and valid(saved.root) and valid(saved.parent)
                    and saved.actor:GetWorld() == session.world and not valid(saved.root:GetAttachParent()) then
                    saved.actor:K2_AttachToComponent(saved.parent, FName(saved.socket), 2, 2, 0, false)
                    if saved.actor.bHidden ~= saved.hidden then saved.actor:SetActorHiddenInGame(saved.hidden) end
                    print(prefix .. "Returned " .. (saved.actor:GetFullName():match("[^%.:/]+$") or "weapon") .. "\n")
                end
            end
        end

        local function requestField(session)
            if not session.host then return true end
            if session.purging then return false end
            local api = FindObject("/Script/Engine.Default__GameplayStatics")
            local ready, shown = true, 0
            for _, entry in ipairs(session.host) do
                -- Streaming around a remote camera can replace a level handle.
                local layer = api:GetStreamingLevel(session.controller, FName(entry.path))
                if not valid(layer) then layer = entry.layer end
                if valid(layer) then
                    if not layer:IsLevelLoaded() then layer:SetShouldBeLoaded(true) end
                    if not layer:IsLevelVisible() then
                        layer:SetShouldBeVisible(true)
                        ready = false
                    else
                        shown = shown + 1
                    end
                end
            end
            return ready, shown
        end

        -- The game purges unloaded levels about once a minute. Asking for the
        -- field sooner revives the old copy, whose scenery loses its fine
        -- detail after a few rounds. Purge it first so a fresh copy loads.
        local function reloadField(session)
            local system = session.host and FindObject("/Script/Engine.Default__KismetSystemLibrary")
            if not valid(system) or not valid(system.CollectGarbage) then
                requestField(session)
                return
            end
            session.purging = true
            system:CollectGarbage()
            Delay(100, function() RunOnGameThread(function()
                session.purging = nil
                if valid(session.controller) and session.controller:GetWorld() == session.world then
                    requestField(session)
                end
            end) end)
        end

        -- Match the game's Reset Camera button. A remote final shot can leave
        -- the field camera behind a wall or facing away from the player.
        local function resetFieldCamera(session)
            local controller = session.controller
            if not session.started or not valid(controller) or controller:GetWorld() ~= session.world then return end
            local pawn, manager = controller.Pawn, controller.PlayerCameraManager
            if not valid(pawn) or pawn ~= session.pawn or not valid(manager) then return end
            local ok, result = pcall(function()
                return CinematicRequest(session.key, "resetCamera", manager, nil,
                    math.floor(pawn:K2_GetActorRotation().Yaw * 100 + 0.5))
            end)
            print(prefix .. (ok and result == 1 and "Field camera reset" or "Field camera left as is") .. "\n")
        end

        local function restoreLayout(session)
            if not session.host then
                cinema.restoreCompanions(session)
                cinema.music.clear(session)
                resetFieldCamera(session)
                print(prefix .. "Released " .. session.target .. "\n")
                cinema.releasing = nil
                return
            end
            -- The field returns one layer at a time, for 20 seconds or more after
            -- a large scene. Leaving early would keep its scenery hidden, and the
            -- next scene would save that as normal. Give up only when it stalls.
            local deadline, progress = os.time() + 30, 0
            local function advanced(amount)
                if amount > progress then deadline, progress = os.time() + 30, amount end
            end
            local function finish()
                if not valid(session.controller) or session.controller:GetWorld() ~= session.world then
                    cinema.releasing = nil
                    return
                end
                local ready, shown = requestField(session)
                advanced(shown or 0)
                if not ready and os.time() < deadline then
                    Delay(100, function() RunOnGameThread(finish) end)
                    return
                end
                local count = fieldActors(session, true)
                advanced(#session.host + count)
                if count < session.actorCount and os.time() < deadline then
                    Delay(500, function() RunOnGameThread(finish) end)
                    return
                end
                if not ready or count < session.actorCount then
                    print(prefix.."Field restore incomplete "..count.."/"..session.actorCount.."\n")
                end
                if session.party and session.controller.Pawn == session.pawn then
                    for _, saved in pairs(session.party) do
                        local actor = saved.actor
                        if valid(actor) and actor:GetWorld()==session.world and saved.hidden~=nil
                            and actor.bHidden~=saved.hidden then actor:SetActorHiddenInGame(saved.hidden) end
                    end
                end
                cinema.restoreCompanions(session)
                cinema.music.clear(session)
                resetFieldCamera(session)
                print(prefix .. "Released " .. session.target .. "\n")
                cinema.releasing = nil
            end
            finish()
        end

        local function unload(session)
            local combatHandoff = session.cameraMask == 2 or session.cameraMask == 3
            restorePartyPositions(session)
            if session.ownsStream then
                session.ownsStream = nil
                session.releaseTicket = CinematicRequest(session.key, "release")
            end
            local function cleanup()
                if not valid(session.controller) or session.controller:GetWorld() ~= session.world then
                    releaseCast(session)
                    cinema.releasing = nil
                    return
                end
                if pending(session, session.releaseTicket) then
                    Delay(100, function() RunOnGameThread(cleanup) end)
                    return
                end
                if session.started and session.party and not session.settled then
                    session.settled = true
                    restorePartyPositions(session)
                    Delay(750, function() RunOnGameThread(cleanup) end)
                    return
                end
                restorePartyPositions(session)
                releaseCast(session)
                for i = #session.tables, 1, -1 do
                    local obj = session.tables[i]
                    if valid(obj) then CinematicRequest(session.key, "unregister", obj, session.region) end
                end
                -- A level can still report loaded after unstream was requested.
                -- Don't let the next session borrow a departing regional table.
                local departing = {}
                for _, instance in ipairs(session.instances or {}) do
                    local layer = instance.layer
                    if valid(layer) then
                        layer:SetShouldBeVisible(false)
                        layer:SetShouldBeLoaded(false)
                        if valid(layer.SetIsRequestingUnloadAndRemoval) then
                            layer:SetIsRequestingUnloadAndRemoval(true)
                        end
                    end
                end
                for i = #session.levels, 1, -1 do
                    local ticket = CinematicRequest(session.levels[i], "unstream")
                    if ticket >= 0 then table.insert(departing, ticket) end
                end
                local function drained()
                    if valid(session.controller) and session.controller:GetWorld() == session.world then
                        for i = #departing, 1, -1 do
                            if pending(session, departing[i]) then
                                Delay(100, function() RunOnGameThread(drained) end)
                                return
                            end
                            departing[i] = nil
                        end
                        -- A combat handoff can move the pawn again as field collision returns.
                        -- Only correct a drop at the original spot, never follow a departing player.
                        if session.started and session.party and combatHandoff
                            and valid(session.pawn) and session.controller.Pawn == session.pawn then
                            local saved = session.party[session.pawn:GetAddress()]
                            if saved then
                                local now, at = session.pawn:K2_GetActorLocation(), saved.at
                                local near = (now.X-at.X)^2 + (now.Y-at.Y)^2 < 100^2
                                session.checks = (session.checks or 0) + 1
                                if near and now.Z < at.Z - 50 then restorePartyPositions(session) end
                                if near and session.checks < 7 then
                                    Delay(500, function() RunOnGameThread(drained) end)
                                    return
                                end
                                print(prefix .. string.format("Field position %.0f %.0f %.0f\n", now.X, now.Y, now.Z))
                            end
                        end
                    end
                    restoreLayout(session)
                end
                drained()
            end
            cleanup()
        end

        -- Runtime actor names can have a different numeric suffix from the
        -- catalog ID. Match the active sequence player when available.
        local function sceneActor(session, actor)
            if not valid(actor) or actor:GetWorld() ~= session.world then return false end
            if valid(actor.SequencePlayer) then return actor.SequencePlayer == session.player end
            return actor:GetFullName():match("[^%.]+$") == session.target
        end

        -- Constraint and bind events can be skipped by a jump. Restore the
        -- destination socket and visibility without firing intervening events.
        local function restoreProps(session, frame)
            local props = session.plan.props
            session.nextProp = nil
            if not props then return end
            local loader = FindObject("/Script/EndGame.Default__EndLevelLoader")
            if not valid(loader) then return end
            local function resolve(name)
                local key = session.aliases and session.aliases[name] or FName(name)
                local actor = loader:FindActorFromWorld(key, 0)
                if valid(actor) and valid(actor.RootComponent) and actor:GetWorld() == session.world then
                    return actor
                end
            end
            local time = (frame - session.first) * 30 / session.fps + 0.0001
            local function latest(keys, follow)
                local key
                for _, candidate in ipairs(keys) do
                    if candidate.frame > time then
                        if follow then
                            local nextFrame = session.first + math.ceil(candidate.frame * session.fps / 30)
                            session.nextProp = math.min(session.nextProp or nextFrame, nextFrame)
                        end
                        break
                    end
                    key = candidate
                end
                return key
            end
            local function note(name, state)
                session.propState = session.propState or {}
                if session.propState[name] ~= state then
                    session.propState[name] = state
                    print(prefix .. "Cinematic prop " .. name .. " " .. state .. "\n")
                end
            end
            for name, keys in pairs(props) do
                local private = name:sub(1,4) == "cut_"
                local key = latest(keys, private)
                local prop = resolve(name)
                if prop and valid(prop.K2_AttachToComponent) then
                    local current = prop:GetAttachParentActor()
                    local layout = sceneActor(session, current) and current or nil
                    if layout then session.sceneActor = layout end
                    local owner = key and key.socket ~= "None" and resolve(key.parent) or nil
                    local component = owner and (owner.Mesh or owner.SkeletalMeshComponent)
                    local socket = prop.RootComponent:GetAttachSocketName():ToString()
                    -- Props without a transform track can start completely
                    -- unparented. Only accept those from the private cast.
                    local owned = layout ~= nil or (private and not valid(current))
                    if not owned and valid(current) then
                        for _, binding in ipairs(keys) do
                            if socket == binding.socket and current == resolve(binding.parent) then
                                owned = private or sceneActor(session, current:GetAttachParentActor())
                                break
                            end
                        end
                    end
                    local bound = owner and owner == current and socket == key.socket
                    if owned and valid(component) and not bound then
                        local anchor = FName(key.socket)
                        if component:DoesSocketExist(anchor) then
                            prop:K2_AttachToComponent(component, anchor, 2, 2, 0, false)
                            bound = prop:GetAttachParentActor() == owner
                                and prop.RootComponent:GetAttachSocketName():ToString() == key.socket
                            if not bound then note(name, "could not bind to " .. key.parent .. "." .. key.socket) end
                        else
                            note(name, "missing socket " .. key.socket)
                        end
                    elseif owned and valid(current) and not layout and (not key or key.socket == "None") then
                        local parent = current:GetAttachParentActor()
                        if not sceneActor(session, parent) then parent = session.sceneActor end
                        if sceneActor(session, parent) and valid(parent.LayoutOffsetComponent) then
                            prop:K2_AttachToComponent(parent.LayoutOffsetComponent, FName("None"), 0, 0, 0, false)
                        end
                    elseif private and key and key.socket ~= "None" and not owned then
                        note(name, "already controlled by " .. current:GetFullName())
                    elseif private and key and key.socket ~= "None" and not valid(component) then
                        note(name, "waiting for " .. key.parent)
                    end
                    if private and owned then
                        local state = latest(keys.visibility, true)
                        if state and (bound or not state.visible) and prop.bHidden == state.visible then
                            prop:SetActorHiddenInGame(not state.visible)
                        end
                    end
                elseif private and key then
                    note(name, "waiting for cast binding")
                end
            end
        end

        local function saveTick(session, item, component)
            session.extraSettings = session.extraSettings or {}
            local id = item:GetAddress()
            local saved = session.extraSettings[id]
            if not saved then
                saved = {part=item, component=component, owner=component and item:GetOwner() or item}
                if component then saved.enabled = item:IsComponentTickEnabled()
                else saved.enabled = item:IsActorTickEnabled() end
                session.extraSettings[id] = saved
            end
            return saved
        end

        -- The game puts an actor to sleep when it leaves a shot and wakes it
        -- when it returns. A jump can restore its visibility without the wake
        -- event, so it glides through the scene in one frozen pose. The body
        -- mesh always ticks while it is on screen, unlike the actor itself.
        local function wake(session, entry)
            local actor, body = entry.actor, entry.body
            if body == nil then
                if valid(actor) then
                    body = actor.Mesh
                    if not valid(body) then body = actor.SkeletalMeshComponent end
                end
                body = valid(body) and body or false
                entry.body = body
                entry.isAwake = body and body.IsComponentTickEnabled
            end
            if not body then return end
            -- Reflected calls add up across a crowd. This one query settles
            -- almost every check, and fails if the mesh has been destroyed.
            local ok, awake = pcall(entry.isAwake, body)
            if not ok then entry.body = false end
            if not ok or awake or not valid(actor) or actor.bHidden or not body.bVisible or body.bHiddenInGame then return end
            for _, part in ipairs(actor:K2_GetComponentsByClass(session.componentClass)) do
                local tick = valid(part) and part.PrimaryComponentTick
                if tick and tick.bCanEverTick and tick.bStartWithTickEnabled and not part:IsComponentTickEnabled() then
                    saveTick(session, part, true)
                    part:SetComponentTickEnabled(true)
                end
            end
            if not actor:IsActorTickEnabled() then
                saveTick(session, actor, false)
                actor:SetActorTickEnabled(true)
            end
            session.woken = (session.woken or 0) + 1
        end

        local function watchCast(session, settled)
            session.watch, session.watched = {}, 0
            local scene = session.sceneActor
            if not valid(scene) or not sceneActor(session, scene) then
                scene = nil
                for _, actor in ipairs(FindObjects("EndCinemaSequenceActor") or {}) do
                    if sceneActor(session, actor) then scene = actor; break end
                end
                session.sceneActor = scene
            end
            if not scene or not valid(scene.GetAttachedActors) then return end
            local cast = {}
            scene:GetAttachedActors(cast, true)
            -- Props in a character's hands are attached one level down.
            if settled then session.carried = {} end
            for _, actor in ipairs(cast) do
                table.insert(session.watch, {actor=actor})
                if settled and valid(actor) and not actor.bHidden then
                    local held = {}
                    actor:GetAttachedActors(held, true)
                    for _, prop in ipairs(held) do table.insert(session.carried, prop) end
                end
            end
            for _, prop in ipairs(session.carried or {}) do table.insert(session.watch, {actor=prop}) end
        end

        -- Check everyone after a seek. During playback, check a few per tick so
        -- a large ensemble does not stall a frame.
        local function wakeShot(session, settled)
            session.componentClass = session.componentClass or FindClass("ActorComponent")
            session.wakeTicks = (session.wakeTicks or 0) + 1
            local ok, message = pcall(function()
                if settled or not session.watch or session.wakeTicks % 300 == 0 then watchCast(session, settled) end
                local count = #session.watch
                for _ = 1, settled and count or math.min(5, math.ceil(count / 12)) do
                    session.watched = session.watched % count + 1
                    wake(session, session.watch[session.watched])
                end
            end)
            if not ok and session.wakeError ~= message then
                session.wakeError = message
                print(prefix .. "Cast wake failed: " .. tostring(message) .. "\n")
            end
        end

        -- When a modular extra leaves a shot, the game can stop its head
        -- mesh while the clothing still ticks. Re-enable just the active
        -- scene's visible parts and rebuild their render state after the jump.
        local function refreshExtras(session)
            if not session.extras then
                session.extras = {}
                for _, actor in ipairs(FindObjects("EndModularCharacter") or {}) do
                    if valid(actor) and actor:GetWorld() == session.world then
                        session.extras[#session.extras+1] = actor
                    end
                end
            end
            for _, actor in ipairs(session.extras) do
                if valid(actor) and not actor.bHidden and sceneActor(session, actor:GetAttachParentActor()) then
                    local head = actor.Mesh
                    if valid(head) and head.bVisible and not head.bHiddenInGame then
                        if not head:IsComponentTickEnabled()
                            or session.extraSettings and session.extraSettings[head:GetAddress()] then
                            for _, part in pairs({head, actor.HairMesh, actor.OptionalAttachMesh0, actor.OptionalAttachMesh1}) do
                                if valid(part) and part.bVisible and not part.bHiddenInGame then
                                    local saved = saveTick(session, part, true)
                                    if saved.tick == nil then
                                        saved.tick, saved.optimize = part.VisibilityBasedAnimTickOption, part.bEnableUpdateRateOptimizations
                                    end
                                    part.VisibilityBasedAnimTickOption = 0
                                    part.bEnableUpdateRateOptimizations = false
                                    part:SetComponentTickEnabled(true)
                                end
                            end
                        end
                        head:SetVisibility(false, false)
                        head:SetVisibility(true, false)
                    end
                end
            end
        end

        local function restoreShot(session, frame, settled)
            if not session.key then return end
            local ok, message = pcall(restoreProps, session, frame)
            if not ok then print(prefix .. "Prop seek failed: " .. tostring(message) .. "\n") end
            if settled then
                ok, message = pcall(refreshExtras, session)
                if not ok then print(prefix .. "Cast refresh failed: " .. tostring(message) .. "\n") end
            end
            if settled then wakeShot(session, true) end
        end

        -- The sequence only fires "play this track" events. The game's music
        -- player then runs on its own clock, so it ignores pauses and seeks.
        cinema.music = (function()
            local music, bgm = {}, {}
            local function connect()
                if valid(bgm.slot) and valid(bgm.control) then return true end
                bgm.statics = FindObject("/Script/SQEXSEAD.Default__SQEXSEADStatics")
                bgm.api = FindObject("/Script/EndGame.Default__EndFieldAPI")
                bgm.story = FindObject("/Script/EndDataBase.Default__EndDataBaseDataBaseAPI")
                if not valid(bgm.statics) or not valid(bgm.api) or not valid(bgm.story) then return false end
                for key, class in pairs({slot="SQEXSEADBGMSlot", control="SQEXSEADBGMSlotController"}) do
                    bgm[key] = nil
                    for _, object in ipairs(FindObjects(class) or {}) do
                        if valid(object) and not object:GetFullName():find("Default__", 1, true) then bgm[key] = object end
                    end
                end
                return valid(bgm.slot) and valid(bgm.control)
            end
            -- Music must never interrupt playback or stay held after an error.
            local function guard(fn)
                return function(session, ...)
                    local ok, message = pcall(fn, session, ...)
                    if ok then return end
                    print(prefix .. "Cutscene music: " .. tostring(message) .. "\n")
                    session.musicMoved, session.musicDue = nil, nil
                    if session.musicHeld then
                        session.musicHeld = nil
                        pcall(function() bgm.statics:ResumeBGM_OptionalFade(0.0) end)
                    end
                end
            end
            local function cues(session)
                if session.cues == nil then
                    local ok, plan = pcall(stagingPlan, session.scene)
                    session.cues = ok and plan.music or false
                    session.jumps = ok and plan.jumps or {}
                end
                return session.cues
            end
            -- Some scenes skip shots by story flag while their music plays on.
            -- List the shots that playback skips on its way to this frame.
            local function skipped(session, frame)
                local list, at = {}, 0
                for _, jump in ipairs(session.jumps) do
                    if jump.frame >= at and jump.frame < frame then
                        local match = not jump.any or #jump.flags == 0
                        for _, flag in ipairs(jump.flags) do
                            local met = bgm.story:IsStoryFlag(FName(flag.name)) == flag.value
                            if jump.any then match = match or met else match = match and met end
                        end
                        local to = jump.other
                        if match then to = jump.to end
                        -- A destination inside a skipped shot keeps timeline time.
                        if to and to <= frame then
                            list[#list+1] = {from=jump.frame, to=to}
                            at = to
                        end
                    end
                end
                return list
            end
            -- The last cue that playback reaches, and how long it has been playing.
            local function cueAt(session, frame)
                local cue
                local skips = skipped(session, frame)
                for _, entry in ipairs(cues(session)) do
                    local reached = entry.frame <= frame
                    for _, skip in ipairs(skips) do
                        if entry.frame > skip.from and entry.frame < skip.to then reached = false end
                    end
                    if reached then cue = entry end
                end
                if not cue then return end
                local elapsed = frame - cue.frame
                for _, skip in ipairs(skips) do
                    if skip.from >= cue.frame then elapsed = elapsed - (skip.to - skip.from) end
                end
                return cue, elapsed / session.fps
            end
            local function loadedTrack(cue)
                local track = FindObject("/Game/Sound/BGM/" .. cue.track .. "." .. cue.track)
                local loaded = valid(bgm.slot.BGM_) and bgm.slot.BGM_.Sound_
                return track, valid(track) and valid(loaded) and loaded:GetFullName() == track:GetFullName()
            end
            local function request(session, cue)
                -- Layer 1 belongs to cutscenes. Without a cue, the field's own
                -- music plays through. Repeating a request changes nothing.
                local name = cue and cue.name or "None"
                if not session.musicDue or session.musicDue.name ~= name then
                    bgm.api:PlayBGM(1, FName(name), 0.0, 0.0, false)
                end
                if session.musicDue then session.musicDue.name = name end
            end
            -- Holds are counted by the game, so each one needs one resume.
            local function resume(session)
                session.musicDue = nil
                if not session.musicHeld then return end
                session.musicHeld = nil
                bgm.statics:ResumeBGM_OptionalFade(0.0)
            end

            music.hold = guard(function(session, moved)
                if moved then session.musicMoved, session.musicDue = true, nil end
                if session.musicHeld or not connect() then return end
                bgm.statics:SuspendBGM_OptionalFade(0.0)
                session.musicHeld = true
            end)

            -- Load the destination's track while the scene is still paused. A new
            -- section of the loaded track would start playing despite the hold.
            music.prepare = guard(function(session, frame)
                if not session.musicHeld or not cues(session) or not connect() then return end
                if bgm.control:IsPlaying() then bgm.control:Stop() end
                local cue = cueAt(session, frame)
                if cue and cue.track and select(2, loadedTrack(cue)) then return end
                request(session, cue)
            end)

            -- Called on every tick until the right track is in the slot.
            music.play = guard(function(session, now)
                if not session.musicHeld then return end
                if not session.musicMoved or not cues(session) or not connect() then
                    session.musicMoved = nil
                    return resume(session)
                end
                local due = session.musicDue
                if not due then
                    due = {deadline=os.time() + 2}
                    session.musicDue = due
                end
                local frame = timelineFrame(session.player:GetCurrentTime())
                local cue, elapsed = cueAt(session, frame)
                request(session, cue)
                local track, ready
                if cue and cue.track then
                    track, ready = loadedTrack(cue)
                    if not ready and not now and os.time() < due.deadline then return end
                end
                session.musicMoved = nil
                resume(session)
                if not valid(track) or cue.track == "bgm_silence" then return end
                -- A playing track ignores seeks, and Set starts it over. This
                -- order in a single tick starts it at the requested time.
                local control = bgm.control
                control:SetStopFadeOutTime(0.0)
                control:Stop()
                control:Set(track)
                if cue.section then control:SetSectionByName(FName(cue.section)) end
                if cue.mode and cue.mode ~= "Mode0" then control:SetModeByName(FName(cue.mode)) end
                control:SetSeekTime(elapsed)
                control:Play()
            end)

            -- A catalog scene has no next event to replace its track, which
            -- would otherwise keep playing in the field.
            music.clear = guard(function(session)
                if session.key and session.started and session.scene and cues(session) and connect() then
                    bgm.api:PlayBGM(1, FName("None"), 0.0, 0.0, false)
                end
            end)

            function music.release(session)
                if session.key then music.clear(session)
                elseif session.musicMoved and valid(session.player) then music.play(session, true) end
                guard(resume)(session)
            end
            return music
        end)()

        -- Fades to black and white are events. A jump can skip the one that
        -- clears the screen, or repeat the one that covers it, so match the
        -- overlay to the timeline. Only adjust an overlay the game created.
        function cinema.fade(session, frame, resume)
            local overlay = "CutScene_FadeCtrl"
            local ok, plan = pcall(stagingPlan, session.scene)
            local menu = FindObject("/Script/EndGame.Default__EndMenuAPI")
            if not ok or not plan.fades or not valid(menu) or not valid(menu.IsFadeFilter)
                or not valid(menu.ChangeFadeFilter) or not valid(menu.RemoveFadeFilter)
                or not menu:IsFadeFilter(overlay) then return end
            local cue
            for _, fade in ipairs(plan.fades) do
                if fade.frame > frame then break end
                cue = fade
            end
            local done = cue and (cue.frames == 0 and 1 or math.min(1, (frame - cue.frame) / cue.frames)) or 1
            local amount = cue and cue.from + (cue.to - cue.from) * done or 0
            if done == 1 and amount <= 0 then
                menu:RemoveFadeFilter(overlay, 0)
                return
            end
            local function shade(alpha) return {R=cue.shade, G=cue.shade, B=cue.shade, A=alpha} end
            menu:ChangeFadeFilter(overlay, shade(amount), 0.0, false, false)
            if resume and done < 1 then
                menu:ChangeFadeFilter(overlay, shade(cue.to), (1 - done) * cue.frames / session.fps, cue.to <= 0, false)
            end
        end

        local function finishSeek(session)
            session.pendingSeek = nil
            local player, rate = session.player, session.seekRate
            session.seekRate = nil
            if rate and valid(player) and sequenceName(player) == session.name then
                player:SetPlayRate(rate)
            end
        end

        function cinema.release()
            local session = cinema.session
            cinema.session = nil
            if not session then return end
            scrubSession = nil
            local player = session.player
            finishSeek(session)
            cinema.music.release(session)
            for _, saved in pairs(session.extraSettings or {}) do
                if valid(saved.part) then
                    if saved.tick ~= nil then
                        saved.part.VisibilityBasedAnimTickOption = saved.tick
                        saved.part.bEnableUpdateRateOptimizations = saved.optimize
                    end
                    -- A visible field actor must stay awake. The event which
                    -- the seek skipped will not run again after release.
                    if not saved.enabled and valid(saved.owner) and saved.owner.bHidden then
                        if saved.component then saved.part:SetComponentTickEnabled(false)
                        else saved.part:SetActorTickEnabled(false) end
                    end
                end
            end
            if session.woken then
                print(prefix .. "Woke " .. session.woken .. " cast members after seeking " .. session.target .. "\n")
            end
            if player and sequence == player then sequence, sequencePaused = nil, false end
            if session.key then
                if not valid(session.controller) or not valid(session.world)
                    or session.controller:GetWorld() ~= session.world then releaseCast(session); return end
                cinema.releasing = true
                reloadField(session)
                if session.started then
                    local function finish()
                        if not valid(session.world) or not valid(session.controller)
                            or session.controller:GetWorld() ~= session.world then
                            releaseCast(session)
                            cinema.releasing = nil
                            return
                        end
                        -- An early release can come before the scene's player appears, or
                        -- while it is still starting. Left alone, it would play to the end.
                        local late = findCinematic(session)
                        if valid(late) then late:Stop() end
                        if CinematicRequest(session.key, "ended") == 1 or CinematicRequest(session.key, "actor") == 0 then
                            unload(session)
                        elseif os.time() < session.releaseDeadline then
                            Delay(100, function() RunOnGameThread(finish) end)
                        else
                            restoreLayout(session)
                            releaseCast(session)
                            print(prefix .. "Rebirth still owns " .. session.target .. ", leaving active levels loaded\n")
                        end
                    end
                    local combatHandoff = session.cameraMask == 2 or session.cameraMask == 3
                    local function returnToField()
                        if valid(session.controller) and session.controller:GetWorld() == session.world and
                            valid(player) and sequenceName(player) == session.name then
                            if combatHandoff then restorePartyPositions(session) end
                            if player:IsPlaying() or player:IsPaused() then player:Stop() end
                            if session.restoreEnd and valid(player) then player.PlaybackSettings.bPauseAtEnd = false end
                            if combatHandoff then restorePartyPositions(session) end
                        end
                        session.releaseDeadline = os.time() + 60
                        finish()
                    end
                    if combatHandoff and session.party and valid(player) and sequenceName(player) == session.name then
                        local function detach()
                            if valid(player) and sequenceName(player) == session.name then
                                if session.first and player:IsPaused() then player:Play() end
                                if session.first and player:IsPlaying() then jumpToFrame(player, session.first) end
                                if player:IsPlaying() then player:Pause() end
                            end
                            if valid(session.controller) and session.controller:GetWorld() == session.world then
                                restorePartyPositions(session)
                            end
                            Delay(150, function() RunOnGameThread(returnToField) end)
                        end
                        -- An early stop can leave the field camera tracking a remote
                        -- combatant. Let the sequence finish its camera handoff first.
                        -- Only a replaced entrance AND exit need this reset. With
                        -- an ordinary entrance the engine can replay the event.
                        if session.cameraMask == 3 and session.restoreEnd and session.last
                            and timelineFrame(player:GetCurrentTime()) < session.last - 1 then
                            if player:IsPaused() then player:Play() end
                            if player:IsPlaying() then jumpToFrame(player, session.last - 2) end
                            Delay(180, function() RunOnGameThread(detach) end)
                        else
                            detach()
                        end
                    else
                        returnToField()
                    end
                else
                    unload(session)
                end
            elseif valid(player) and sequenceName(player) == session.name then
                if session.resume and player:IsPaused() then player:Play()
                elseif not session.resume and player:IsPlaying() then player:Pause() end
            end
        end

        local function prepared(session)
            return stage(session) and CinematicRequest(session.key, "ready") == 1
        end

        function cinema.control(action, value, live)
            local session = cinema.session
            if session.key and not session.player then
                if os.time() >= session.deadline then
                    error("Rebirth could not finish staging " .. session.target .. ". Waiting for " ..
                        (session.waiting or "the cinematic player") .. ".", 0)
                end
                assert(valid(session.controller) and session.controller:GetWorld() == session.world, "The game world changed.")
                if not session.started then
                    if session.probe or not prepared(session) then return {"loading"} end
                    local active, reason = findCinematic({target="current"})
                    assert(not active and reason ~= "multiple", "Another cinematic started while loading.")
                    if session.offshore then offshoreScenery(session) end
                    session.beacons = fieldBeacons(session)
                    stageScenery(session)
                    assert(CinematicRequest(session.key, "play") == 1, "Rebirth rejected cinematic playback.")
                    session.started = true
                    for _, saved in pairs(session.party or {}) do
                        if saved.standIn and valid(saved.actor) and saved.hidden == false then
                            saved.actor:SetActorHiddenInGame(true)
                        end
                    end
                    setPreviewUi("hide", false, true)
                end
            end
            if not session.player then
                local player, scene = findCinematic(session)
                if not player and session.key then return {"loading"} end
                if not player then return {scene == "multiple" and "multiple" or "waiting"} end
                local first, rate = timelineFrame(player:GetStartTime())
                local last = timelineFrame(player:GetEndTime())
                assert(first and last and last > first and rate.Numerator > 0 and rate.Denominator > 0,
                    "Invalid cinematic timeline.")
                session.first, session.last = first, last
                session.fps = rate.Numerator / rate.Denominator
                session.scene, session.name = scene, sequenceName(player)
                session.player, session.resume = player, player:IsPlaying()
                -- New maps are still registering while the scene is staged, so an
                -- order set there does not hold.
                if session.plan then cinema.orderBakedLights(session) end
                if liveGameUi then liveGameUi.lastCamera = nil end
                -- An on-demand battle sequence has no live encounter to resume.
                -- Keep its final shot until the user releases the player.
                if session.key and player.PlaybackSettings and player.PlaybackSettings.bPauseAtEnd == false then
                    player.PlaybackSettings.bPauseAtEnd = true
                    session.restoreEnd = true
                    print(prefix .. "Holding the final frame of " .. session.target .. "\n")
                end
                if not session.key then
                    if session.resume then player:Pause() end
                    assert(player:IsPaused(), "The cutscene could not be paused.")
                end
                sequence, sequencePaused = player, player:IsPaused()
                print(prefix .. string.format("Attached to %s frames %d..%d (%d/%d fps)\n",
                    session.name, first, last, rate.Numerator, rate.Denominator))
            end
            local player = session.player
            if session.key and liveGameUi then liveGameUi.expires = os.time() + 15 end
            if not valid(player) or sequenceName(player) ~= session.name
                or not (player:IsPlaying() or player:IsPaused()) then
                error("The cutscene has ended.", 0)
            end
            local first, last, fps = session.first, session.last, session.fps
            if action ~= "status" then
                if action ~= "seek" then session.scrubOrigin = nil end
                if session.seekRate and action ~= "seek" then
                    jumpToFrame(player, session.pendingSeek.target)
                    restoreShot(session, session.pendingSeek.target, true)
                end
                finishSeek(session)
            end
            if action == "play" then
                if timelineFrame(player:GetCurrentTime()) >= last - 1 then
                    cinema.music.hold(session, true)
                    jumpToFrame(player, first)
                end
                player:Play()
                if session.scrubbed then cinema.fade(session, timelineFrame(player:GetCurrentTime()), true) end
                cinema.music.play(session)
                if session.key and session.plan.props then
                    session.nextProp = timelineFrame(player:GetCurrentTime()) + 1
                end
            elseif action == "seek" or action == "pause" then
                if action == "seek" then
                    session.scrubbed = true
                    cinema.music.hold(session, true)
                    local seconds = assert(tonumber(value), "Invalid cutscene position")
                    local target = math.min(last - 1, first + math.max(0, math.floor(seconds * fps + 0.5)))
                    local start = target
                    -- Pausing in the jump callback freezes the previous skeletal
                    -- pose even though the camera and root transforms have moved.
                    -- Give streamed actors several ticks at the requested shot.
                    -- A zero rate suppresses animation updates, so advance less
                    -- than one frame while the pose and camera bindings settle.
                    if session.key and valid(player.GetPlayRate) and valid(player.SetPlayRate) then
                        session.seekRate = player:GetPlayRate()
                        -- On the first large jump in a crowd, let the engine
                        -- bind background motion at normal speed. Never replay
                        -- a lead-in while dragging or stepping a few frames.
                        local origin = session.scrubOrigin or timelineFrame(player:GetCurrentTime())
                        session.scrubOrigin = live and origin or nil
                        local lead = math.ceil(2 * fps)
                        if session.crowd and not live and target >= first + lead
                            and math.abs(target - origin) >= lead then
                            start = target - lead
                            player:SetPlayRate(1)
                        else
                            player:SetPlayRate(0.8 / fps)
                        end
                    end
                    if player:IsPaused() then player:Play() end
                    jumpToFrame(player, start)
                    if not session.seekRate and player:IsPlaying() then player:Pause() end
                    if timelineFrame(player:GetCurrentTime()) ~= start then
                        finishSeek(session)
                        error("Cutscene seek was rejected.")
                    end
                    cinema.fade(session, start)
                    -- A jump across shots can spawn the camera after the first
                    -- evaluation. Re-evaluate the same frame once bindings exist.
                    if session.key then
                        restoreShot(session, start, not live)
                        local token = {target=target, deadline=os.time()+5}
                        session.pendingSeek = token
                        local function settle()
                            if cinema.session ~= session or session.pendingSeek ~= token then return end
                            if valid(player) and sequenceName(player) == session.name
                                and (player:IsPaused() or session.seekRate and player:IsPlaying()) then
                                if start < target and player:IsPlaying() then
                                    if timelineFrame(player:GetCurrentTime()) >= target then
                                        session.crowd = nil
                                    elseif os.time() < token.deadline then
                                        Delay(15, function() RunOnGameThread(settle) end)
                                        return
                                    end
                                end
                                if player:IsPaused() then player:Play() end
                                jumpToFrame(player, target)
                                if player:IsPlaying() then player:Pause() end
                                restoreShot(session, target, true)
                                cinema.fade(session, target)
                                cinema.music.prepare(session, target)
                            end
                            finishSeek(session)
                        end
                        Delay(session.seekRate and 550 or 90, function() RunOnGameThread(settle) end)
                    end
                elseif player:IsPlaying() then
                    player:Pause()
                end
            end
            sequencePaused = session.seekRate ~= nil or player:IsPaused()
            if live then return end
            -- Also covers the held final frame and pauses made by the game.
            if sequencePaused then cinema.music.hold(session) else cinema.music.play(session) end
            local frame = session.pendingSeek and session.pendingSeek.target or timelineFrame(player:GetCurrentTime())
            return {string.format("%.6f\t%.6f\t%s\t%s", (frame-first)/fps, (last-first)/fps,
                sequencePaused and "paused" or "playing", session.scene or "")}
        end

        -- Developer smoke test. Run only from idle gameplay, using an explicit
        -- list of catalog IDs. Stop on a world change or an incomplete release.
        register("rfportrait_audit", function(args)
            if args[1] == "props" then
                local s = cinema.session
                assert(s and s.key and valid(s.player) and sequenceName(s.player) == s.name, "No catalog scene")
                local loader = FindObject("/Script/EndGame.Default__EndLevelLoader")
                local frame = timelineFrame(s.player:GetCurrentTime())
                for name in pairs(s.plan.props or {}) do
                    local actor = loader:FindActorFromWorld(FName(name), 0)
                    local detail = "absent"
                    if valid(actor) and actor:GetWorld() == s.world and valid(actor.RootComponent) then
                        local parent = actor:GetAttachParentActor()
                        local at = actor:K2_GetActorLocation()
                        detail = string.format("%s %s.%s at %.1f %.1f %.1f",
                            actor.bHidden and "hidden" or "visible",
                            valid(parent) and parent:GetFullName():match("[^%.]+$") or "-",
                            actor.RootComponent:GetAttachSocketName():ToString(), at.X, at.Y, at.Z)
                    end
                    print(prefix .. "Prop audit " .. s.target .. " " .. frame .. " " .. name .. " " .. detail .. "\n")
                end
                return
            end
            if args[1] == "stop" then
                if cinema.audit then cinema.audit.stop = true end
                return
            end
            assert(not cinema.session and not cinema.audit and not cinema.releasing and not studioCamera,
                "Pause the preview and release any active cinematic first.")
            local controller = GetPlayerController()
            assert(valid(controller) and valid(controller.Pawn), "Load a save first.")
            local world = controller:GetWorld()
            local mode = table.remove(args, 1)
            assert(mode == "play" or mode == "probe", "Expected play or probe")
            for _, id in ipairs(args) do stagingPlan(id) end
            local run = {}
            cinema.audit = run
            local index, current, started, deadline, frame = 0
            local function record(status, detail)
                local file = assert(io.open(poseDirectory .. "/cutscene-audit.tsv", "a"))
                file:write(os.time(), "\t", mode, "\t", args[index] or "-", "\t", status, "\t",
                    tostring(detail or ""):gsub("[\r\n\t]", " "), "\n")
                file:close()
            end
            local function tick()
                if run.stop or cinema.audit ~= run or not valid(controller) or controller:GetWorld() ~= world
                    or not valid(controller.Pawn) then error("Audit stopped") end
                if current and cinema.session ~= current then error("Session changed") end
                if not current then
                    if cinema.releasing then
                        assert(os.time() < deadline, "Release timed out")
                        return
                    end
                    if index == #args then return true end
                    index = index + 1
                    started = os.time()
                    record("start")
                    studioActions.cutscene(args[index], "start", mode == "probe")
                    current = cinema.session
                    return
                end
                if mode == "probe" then
                    assert(os.time() < current.deadline, "Staging timed out at " .. (current.waiting or "cinematic readiness"))
                    if not prepared(current) then return end
                else
                    cinema.control("status")
                    if not current.player then return end
                    local now = timelineFrame(current.player:GetCurrentTime())
                    if not frame then frame = now; return end
                    if now <= frame then assert(os.time() - started < 60, "No frame advance"); return end
                end
                local missing = current.skipped
                for _, key in ipairs(current.levels) do
                    if CinematicRequest(key, "loaded") == 0 then table.insert(missing, key:ToString()) end
                end
                record(mode == "play" and "advanced" or "ready",
                    string.format("%ds levels=%d cast=%d absent=%s", os.time()-started, #current.levels + #(current.instances or {}),
                        #(current.cast or {}), table.concat(missing, ",")))
                studioActions.end_studio()
                deadline, current, frame = os.time()+25, nil, nil
            end
            Repeat(100, function()
                local ok, done = pcall(tick)
                if ok and not done then return false end
                if not ok and current and current == cinema.session then pcall(studioActions.end_studio) end
                cinema.audit = nil
                record(ok and "finished" or "error", done)
                return true
            end)
        end)

        -- These open by seating every rider of a running chocobo race with
        -- Clip_ChocoboRiderConstraint. Without the race, Rebirth crashes.
        cinema.races = {EV_GOLDE_3090=true, EV_GOLDE_6050=true, EV_GOLDE_6090=true, EV_GOLDE_6100=true}

        studioActions.cutscene = function(target, mode, probe)
            assert(target == "current" or target:match("^EV_[%w]+_%d+$"), "Invalid cutscene ID")
            assert(mode ~= "start" or probe or not cinema.races[target],
                "This scene needs a running chocobo race and would crash Rebirth. Use Wait for It in the Game instead.")
            studioActions.end_studio()
            local session = {target = target, probe = probe == true, skipped = {}}
            if mode == "start" then
                assert(target ~= "current" and CinematicRequest, "Update the native bridge for on-demand playback.")
                local controller = GetPlayerController()
                assert(valid(controller) and valid(controller.Pawn), "Load a save in Rebirth before playing a cutscene.")
                local active, reason = findCinematic({target="current"})
                assert(not active and reason ~= "multiple", "A cinematic is already active.")
                session.controller, session.world = controller, controller:GetWorld()
                assert(valid(session.world), "The game world is unavailable.")
                assert(not cinema.releasing, "The previous scene is still unloading. Try again in a moment.")
                session.key, session.deadline = FName(target), os.time() + 60
                session.levels, session.tables, session.tickets, session.requests = {}, {}, {}, {}
                session.expected = {}
                rememberParty(session)
            end
            cinema.session = session
            local ok, result = pcall(cinema.control, "status")
            if not ok then cinema.release(); error(result, 0) end
            Repeat(16, function()
                if cinema.session ~= session then return true end
                if session.player then pollStudioScrub() end
                if session.musicDue and valid(session.player) then cinema.music.play(session) end
                -- Shots after a seek can also miss their wake event. Playback
                -- which was never scrubbed needs no checks.
                if session.key and session.scrubbed and valid(session.player) and session.player:IsPlaying() then
                    wakeShot(session)
                end
                -- On resume, the game can hide a prop again when a handoff
                -- runs without its earlier bind event. Recheck only at key
                -- boundaries, once the native player has evaluated the frame.
                if session.nextProp and not session.pendingSeek and valid(session.player)
                    and session.player:IsPlaying() then
                    local frame = timelineFrame(session.player:GetCurrentTime())
                    if frame >= session.nextProp and sequenceName(session.player) == session.name then
                        restoreShot(session, frame, false)
                    end
                end
                return false
            end)
            return result
        end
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
    Repeat(1000, function()
        if studioOwner and not watchdogQueued then
            watchdogQueued = true
            RunOnGameThread(function()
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
        local controller = GetPlayerController()
        local current = controller.PlayerCameraManager.ViewTarget.Target
        assert(valid(current) and current:GetFullName() == studioCamera.actor:GetFullName(),
            "The preview camera is not active in Rebirth")
        local system = FindObject("/Script/Engine.Default__KismetSystemLibrary")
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
                        Delay(700, function()
                            RunOnGameThread(function()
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
                RunOnGameThread(function()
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
                            Delay(25, settle)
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
            Delay(25, settle)
        elseif highScale then
            assert(id and id:match("^%d+$"), "Invalid Max settings capture request")
            local restore = startMaxScreenshotQuality(view, system, world, controller, id)
            view.screenshotPending = true
            view.screenshotWarming = portraitBatch or nil
            Delay(1500, function()
                RunOnGameThread(function()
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
            Delay(12000, function() RunOnGameThread(restore) end)
        elseif solo then
            Delay(100, function()
                RunOnGameThread(function()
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
            Delay(1, function()
                RunOnGameThread(function() runStudioCommand(action) end)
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
                if cinema.session and action ~= "status" and action ~= "play" and action ~= "pause"
                    and action ~= "seek" and action ~= "end_studio" and action ~= "catalog" then
                    result = "Release the active cutscene first."
                elseif cinema.releasing and (action == "cutscene" or action == "outfit") then
                    -- The field, party, and camera are still being handed back.
                    result = "The previous scene is still unloading. Try again in a moment."
                elseif preparationFailure then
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
            if action == "load" or action == "scene" or action == "cutscene" then scrubSession = id end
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
        for _, component in ipairs(FindObjects("SkeletalMeshComponent") or {}) do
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
        BindStudioHotkey(key, function()
            RunOnGameThread(function()
                local ok, message = pcall(action)
                if not ok then print(prefix .. tostring(message) .. "\n") end
            end)
        end)
    end

    bindCutscene(0x75, toggleSequence)
    bindCutscene(0x76, function() seekSequence(nil, 1) end)
    bindCutscene(0x77, function() seekSequence(nil, -1) end)
    bindCutscene(0x78, function()
        currentSequence()
        assert(sequencePaused, "Pause the cutscene before saving")
        local frame = timelineFrame(sequence:GetCurrentTime())
        local name = meshFilter:gsub("[^%w_-]", "_"):sub(1, 30) .. "-" .. os.date("%Y%m%d-%H%M%S") .. "-" .. frame
        saveCutscenePose(name, meshFilter)
    end)
    bindCutscene(0x74, function() runStudioCommand(studioActions.close) end)


    BindStudioHotkey(0x79, LaunchStudio)

    commandPath = commandPath .. "/portrait-command.txt"
    local function dispatchCommand(command)
        local args = {}
        for token in command:gmatch("%S+") do args[#args + 1] = token end
        local handler = handlers[table.remove(args, 1)]
        if not handler then return false end
        RunOnGameThread(function() handler(args) end)
        return true
    end

    local function receiveCommand()
        local file = io.open(commandPath, "r")
        if not file then return end
        local command = file:read("*l")
        file:close()
        if not os.remove(commandPath) then
            Delay(30, receiveCommand)
            return
        end
        if command then dispatchCommand(command) end
    end
    RegisterMailbox(receiveCommand)
    RegisterStudioConsole(dispatchCommand)
    print(prefix .. "Local command file: " .. commandPath .. "\n")
end

local lastSentAt = 0
local heartbeatIntervalMs = 250
local wasDriving = false
local wasSeated = false
local lastDamageAt = 0
local damageCooldownMs = 100
local TIMER_WRAP_MS = 4294967296

-- GetGameTimer is a wrapping 32-bit millisecond clock. Modular subtraction
-- keeps heartbeat and damage throttling correct across its wrap boundary.
local function elapsedSince(now, previous)
    return (now - previous) % TIMER_WRAP_MS
end

local function sendVehicleState(throttle, brake, speedKmh, gear, vehicleModelHash, engineRevRatio, isDriver, drivingVehicle, seatedVehicle)
    SendNUIMessage({
        type = 'controller-hub:vehicle',
        source = 'fivem',
        throttle = throttle,
        brake = brake,
        speedKmh = speedKmh,
        gear = gear,
        vehicleModelHash = vehicleModelHash,
        engineRevRatio = engineRevRatio,
        isDriver = isDriver == true,
        drivingVehicle = drivingVehicle == true,
        seatedVehicle = seatedVehicle == true
    })
end

CreateThread(function()
    while true do
        Wait(50)
        local ped = PlayerPedId()
        local vehicle = 0
        local driving = false
        local seatedVehicle = false
        local now = GetGameTimer()
        if ped ~= 0 and IsPedInAnyVehicle(ped, false) then
            vehicle = GetVehiclePedIsIn(ped, false)
            seatedVehicle = vehicle ~= 0
            driving = seatedVehicle and GetPedInVehicleSeat(vehicle, -1) == ped
        end

        if driving then
            -- Heartbeat continues even when pedal values are unchanged.
            if elapsedSince(now, lastSentAt) >= heartbeatIntervalMs then
                local throttle = math.max(0.0, math.min(1.0, GetControlNormal(0, 71)))
                local brake = math.max(0.0, math.min(1.0, GetControlNormal(0, 72)))
                local speedKmh = GetEntitySpeed(vehicle) * 3.6
                local gear = GetVehicleCurrentGear(vehicle)
                -- GetEntityModel returns the native GTA model hash. Resolve it
                -- locally against the edition-scoped reference database.
                local vehicleModelHash = GetEntityModel(vehicle)
                sendVehicleState(throttle, brake, speedKmh, gear, vehicleModelHash, GetVehicleCurrentRpm(vehicle), true, true, true)
                lastSentAt = now
            end
        elseif seatedVehicle then
            -- Revoke driver authority immediately on driver-to-passenger changes,
            -- then keep only a low-rate anonymous occupancy heartbeat.
            if wasDriving or elapsedSince(now, lastSentAt) >= heartbeatIntervalMs then
                sendVehicleState(0.0, 0.0, nil, nil, nil, nil, false, false, true)
                lastSentAt = now
            end
        elseif wasDriving or wasSeated then
            -- Reset immediately on leaving the vehicle or losing seat context.
            sendVehicleState(0.0, 0.0, nil, nil, nil, nil, false, false, false)
            lastSentAt = now
        end
        wasDriving = driving
        wasSeated = seatedVehicle
    end
end)

AddEventHandler('onResourceStop', function(resourceName)
    if resourceName == GetCurrentResourceName() then
        sendVehicleState(0.0, 0.0, nil, nil, nil, nil, false, false, false)
    end
end)

AddEventHandler('gameEventTriggered', function(name, args)
    if name ~= 'CEventNetworkEntityDamage' or type(args) ~= 'table' then return end
    local playerPed = PlayerPedId()
    if not playerPed or playerPed == 0 or args[1] ~= playerPed then return end
    local now = GetGameTimer()
    if elapsedSince(now, lastDamageAt) < damageCooldownMs then return end
    lastDamageAt = now
    SendNUIMessage({ type = 'controller-hub:damage', intensity = 0.65 })
end)

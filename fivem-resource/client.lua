local lastSentAt = 0
local heartbeatIntervalMs = 250
local wasDriving = false
local lastDamageAt = 0
local damageCooldownMs = 100

local function sendVehicleState(throttle, brake)
    SendNUIMessage({
        type = 'controller-hub:vehicle',
        throttle = throttle,
        brake = brake
    })
end

CreateThread(function()
    while true do
        Wait(50)
        local ped = PlayerPedId()
        local driving = false
        local now = GetGameTimer()
        if ped ~= 0 and IsPedInAnyVehicle(ped, false) then
            local vehicle = GetVehiclePedIsIn(ped, false)
            driving = vehicle ~= 0 and GetPedInVehicleSeat(vehicle, -1) == ped
        end

        if driving then
            -- Heartbeat continues even when pedal values are unchanged.
            if now - lastSentAt >= heartbeatIntervalMs then
                local throttle = math.max(0.0, math.min(1.0, GetControlNormal(0, 71)))
                local brake = math.max(0.0, math.min(1.0, GetControlNormal(0, 72)))
                sendVehicleState(throttle, brake)
                lastSentAt = now
            end
        elseif wasDriving then
            -- Reset when leaving the car, changing seats, or losing driver status.
            sendVehicleState(0.0, 0.0)
        end
        wasDriving = driving
    end
end)

AddEventHandler('onResourceStop', function(resourceName)
    if resourceName == GetCurrentResourceName() then
        sendVehicleState(0.0, 0.0)
    end
end)

AddEventHandler('gameEventTriggered', function(name, args)
    if name ~= 'CEventNetworkEntityDamage' or type(args) ~= 'table' then return end
    local playerPed = PlayerPedId()
    if not playerPed or playerPed == 0 or args[1] ~= playerPed then return end
    local now = GetGameTimer()
    if now - lastDamageAt < damageCooldownMs then return end
    lastDamageAt = now
    SendNUIMessage({ type = 'controller-hub:damage', intensity = 0.65 })
end)

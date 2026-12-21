local lastSentAt = 0
local sendIntervalMs = 100
local wasInVehicle = false
local lastThrottle = -1.0
local lastBrake = -1.0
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
        Wait(25)
        local ped = PlayerPedId()
        local inVehicle = ped ~= 0 and IsPedInAnyVehicle(ped, false)
        local now = GetGameTimer()

        if inVehicle then
            local vehicle = GetVehiclePedIsIn(ped, false)
            local driver = GetPedInVehicleSeat(vehicle, -1) == ped
            if driver and now - lastSentAt >= sendIntervalMs then
                local throttle = math.max(0.0, math.min(1.0, GetControlNormal(0, 71)))
                local brake = math.max(0.0, math.min(1.0, GetControlNormal(0, 72)))
                -- Send only meaningful changes; the native HID worker also deduplicates trigger states.
                if math.abs(throttle - lastThrottle) >= 0.035 or math.abs(brake - lastBrake) >= 0.035 then
                    sendVehicleState(throttle, brake)
                    lastThrottle = throttle
                    lastBrake = brake
                end
                lastSentAt = now
            end
            wasInVehicle = true
        elseif wasInVehicle then
            sendVehicleState(0.0, 0.0)
            lastThrottle = 0.0
            lastBrake = 0.0
            wasInVehicle = false
        end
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

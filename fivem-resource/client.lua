local lastDamageAt = 0
local damageCooldownMs = 100

AddEventHandler('gameEventTriggered', function(name, args)
    if name ~= 'CEventNetworkEntityDamage' or type(args) ~= 'table' then
        return
    end

    local playerPed = PlayerPedId()
    local victim = args[1]
    if not playerPed or playerPed == 0 or victim ~= playerPed then
        return
    end

    local now = GetGameTimer()
    if now - lastDamageAt < damageCooldownMs then
        return
    end
    lastDamageAt = now

    -- Client Lua cannot issue arbitrary HTTP requests. Forward the event to
    -- this resource's NUI page, which relays it to Controller Hub on localhost.
    SendNUIMessage({
        type = 'controller-hub:damage',
        intensity = 0.65
    })
end)

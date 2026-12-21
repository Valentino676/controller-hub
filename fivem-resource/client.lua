local lastDamageAt = 0
local damageCooldownMs = 100
local bridgeUrl = 'http://127.0.0.1:47831/event'

local function sendDamageEvent()
    PerformHttpRequest(bridgeUrl, function(statusCode)
        -- 204 means Controller Hub accepted the event. Keep this callback quiet:
        -- gameplay must never be interrupted by bridge availability.
    end, 'POST', json.encode({
        event = 'damage',
        intensity = 0.65
    }), {
        ['Content-Type'] = 'application/json'
    })
end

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

    sendDamageEvent()
end)

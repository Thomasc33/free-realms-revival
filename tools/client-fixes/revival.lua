-- Free Realms Revival additions, run once after the game's own interface scripts have loaded.
-- 1. "Add Station Cash" gives free Station Cash and returns to the item instead of the card page.
-- 2. The shop's "Sort By" menu gets the options the client fails to supply.
-- 3. Every way to the membership sales page, which sells nothing here, says that all are members.
local CASH, closing, telling = "realm sc 5000", 0, 0

-- "Buy" and "Add Station Cash" enter the same state, so the pointer tells them apart.
-- The shop window is always 1024 x 800.
local function onAddButton()
  local ok, inside = pcall(function()
    local x, y = Ui.GetMousePos()
    local left, top = Window.Find("Main.wndMarketplace"):GetPosition()
    x, y = x - left, y - top
    return x > 790 and x < 980 and y > 688 and y < 730
  end)
  return ok and inside
end

local shop = Main_wndMarketplace_swfMarketplace_OnUserEvent
function Main_wndMarketplace_swfMarketplace_OnUserEvent(event, value, ...)
  if closing == 0 and (event == "getStationCashSkus" -- only the credit card page asks for these
      or (event == "AS_Print" and value == "ENTERING STATE MAINPURCHASESC" and onAddButton())) then
    closing = 3 -- the page finishes opening first, then OnUpdate puts the item back
    Ui.ProcessChatCommand(CASH)
    if event == "getStationCashSkus" then return end
  end
  return shop(event, value, ...)
end

local parse = DataSourceMethods.ParseDs
DataSourceMethods.ParseDs = function(self, name, item, prop, keyval)
  local result = parse(self, name, item, prop, keyval)
  if result or name ~= "BaseClient.ItemSortTypes" then return result end
  item, prop, keyval = item or "~~", prop or "|", keyval or "::"
  local rows = {} -- ids and text ids from the client's own ItemSortTypes.txt
  for i, row in ipairs({ { 1, 412129 }, { 2, 412585 }, { 4, 412586 }, { 3, 412712 }, { 5, 412588 } }) do
    rows[i] = "Id" .. keyval .. row[1] .. prop .. "SortId" .. keyval .. row[1] .. prop
      .. "Name" .. keyval .. tostring((Ui.GetStringById(row[2])))
  end
  return table.concat(rows, item)
end

local function membership(page)
  page = tostring(page)
  return page == MarketplaceEnum.MEMBERSHIP or page == MarketplaceEnum.MEMBERSHIP_SC
end

-- Every "Membership" and "Upgrade" button of the interface opens the shop on that page. The welcome
-- window and others close themselves right after, so OnUpdate shows the message a moment later.
for _, name in ipairs({ "Show", "SetMarketplaceState" }) do
  local open = MarketplaceHandler[name]
  MarketplaceHandler[name] = function(self, page, ...)
    if membership(page) then telling = 3 return end
    return open(self, page, ...)
  end
end

local addButton = NavigationHandler.AddButton
function NavigationHandler.AddButton(self, icon, label, value, ...)
  if label == MarketplaceStrings.MEMBERSHIP and membership(value) then return end
  return addButton(self, icon, label, value, ...)
end

local update = OnUpdate
function OnUpdate(...)
  update(...)
  if telling > 0 then
    telling = telling - 1
    if telling == 0 then
      pcall(function()
        UtilityWindow:Show()
        UtilityWindow:SetText("You are a member!",
          "Everyone is a member here, for free. Every job, quest and game is open to you.")
      end)
    end
  end
  if closing > 0 then
    closing = closing - 1
    if closing == 0 then
      local movie = GfxCtrl.Find(MarketplaceHandler.swfName)
      if movie then pcall(movie.Invoke, movie, "hideItemPreview") end
    end
  end
end

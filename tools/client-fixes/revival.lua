-- Free Realms Revival additions, run once after the game's own interface scripts have loaded.
-- 1. "Add Station Cash" gives free Station Cash and returns to the item instead of the card page.
-- 2. The shop's "Sort By" menu gets the options the client fails to supply.
-- 3. A game the player cannot start yet says which job and level it needs.
-- 4. The "Press X" prompt follows a change of the window's size.
-- 5. The help and video buttons, whose web pages are gone, say so in a message window.
-- 6. Every way to the membership sales page, which sells nothing here, says that all are members.
-- 7. The welcome window's "Update Notes" are ours instead of the hotfix of February 2014.
-- 8. The welcome window's "Daily Activity" and the calendar's chest start the Daily Wheel.
-- 9. The bars come back when the window for picking a pet, house or mount closes.
local CASH, closing = "realm sc 5000", 0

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

-- Messages wait their turn: one at a time, and a few pictures late, because the welcome window and
-- others close themselves right after their button was pressed.
local messages, pause = {}, 0
local function tell(title, text)
  for _, waiting in ipairs(messages) do if waiting[1] == title then return end end
  messages[#messages + 1], pause = { title, text }, 3
end

local function tellNext()
  if #messages == 0 then return end
  pause = pause - 1
  if pause > 0 or UtilityWindow.isVisible then return end
  local message = messages[1]
  for i = 1, #messages do messages[i] = messages[i + 1] end
  pcall(function()
    UtilityWindow:Show()
    UtilityWindow:SetText(message[1], message[2])
  end)
end

local function membership(page)
  page = tostring(page)
  return page == MarketplaceEnum.MEMBERSHIP or page == MarketplaceEnum.MEMBERSHIP_SC
end

local MEMBER = "Everyone is a member here, for free. Every job, quest and game is open to you."

-- Many windows close themselves, bars and map still away, and leave it to the shop to bring those
-- back. Each window that has the screen is in Context; "ShowMain" and "ShowMinigame" are the client's
-- own notes there that the bars must return.
local back = 0
local function bringBack()
  local top = Client.ContextDepth > 0 and Context.mList[Client.ContextDepth].Name
  if top == "ShowMain" or top == "ShowMinigame" then
    Context:CallQuit(true)
  elseif top or ActivityPortal.isShown or WelcomeHandler.isVisible then
    return
  elseif not HUD.inMiniGame then
    if not HUD.mainShown then HUD:showMain() end
  elseif not ScoreScreen.isActive and not MinigameStartScreen.visible and not VehicleGarage.visible
    and not MinigameTitleBar.visible then -- a game that is a movie, like the wheel, has only that bar
    HUD:showMinigame() -- also when the town's bars are up: the inventory brings those back in a battle too
    GameDock.disabled = false
    GameDock:Show()
    GameDock:SetState(RespawnWindow.isVisible and GameDock.DISABLED_STATE or GameDock.MINIGAME_STATE)
  end
end

-- Every "Membership" and "Upgrade" button of the interface opens the shop on that page.
for _, name in ipairs({ "Show", "SetMarketplaceState" }) do
  local show = MarketplaceHandler[name]
  MarketplaceHandler[name] = function(self, page, ...)
    if membership(page) then
      tell("You are a member!", MEMBER)
      back = 2 -- before the message, which is a window with the screen too
      return
    end
    return show(self, page, ...)
  end
end

-- The welcome window's membership offers come this way, which goes on with the page it just opened.
function MarketplaceHandler.SetToMembershipSku(self) self:Show(MarketplaceEnum.MEMBERSHIP) end

-- These two put a minigame's start or score screen away first; now it just stays.
local function member() tell("You are a member!", MEMBER) end
MinigameStartScreen.UpgradeButtonRelease, MinigameStartScreen.HideToMembership = member, member
ScoreScreen.HideToUpgrade = member

local addButton = NavigationHandler.AddButton
function NavigationHandler.AddButton(self, icon, label, value, ...)
  if label == MarketplaceStrings.MEMBERSHIP and membership(value) then return end
  return addButton(self, icon, label, value, ...)
end

local update = OnUpdate
function OnUpdate(...)
  update(...)
  tellNext()
  if back > 0 and not UtilityWindow.isVisible then
    back = back - 1
    if back == 0 then pcall(bringBack) end
  end
  if closing > 0 then
    closing = closing - 1
    if closing == 0 then
      local movie = GfxCtrl.Find(MarketplaceHandler.swfName)
      if movie then pcall(movie.Invoke, movie, "hideItemPreview") end
    end
  end
end

-- The server only says yes or no for each game (CanPlayerJoin). The jobs follow the Games window's
-- categories. The levels are the server's own, by activity id: `required_job_rank` in recipes.json and
-- the rank floors in mining.rs and mail_sorting.rs.
local JOBS = { [12] = "Chef", [14] = "Blacksmith", [15] = "Chef", [19] = "Miner", [21] = "Miner" }
local RECIPES = { [12] = true, [14] = true, [21] = true }
local MAIL = { [414] = true, [415] = true, [416] = true, [567] = true, [1037] = true, [1038] = true }
local LEVELS = { [401] = 5, [402] = 9, [415] = 5, [416] = 9, [425] = 4, [427] = 4, [429] = 5, [434] = 15,
  [438] = 16, [440] = 20, [443] = 4, [444] = 8, [445] = 10, [456] = 5, [458] = 5, [459] = 15, [462] = 10,
  [465] = 10, [467] = 15, [471] = 15, [473] = 20, [475] = 20, [567] = 13, [573] = 15, [574] = 12,
  [575] = 20, [576] = 16, [577] = 13, [578] = 17, [1037] = 13, [1038] = 5 }
local BATTLES, GARAGE = 10, 1079

local function anyOpen(category)
  local rows = DsTable.Find("Activities.Category" .. category)
  for row = 0, (rows and rows:GetRowCount() or 0) - 1 do
    if tonumber(rows:GetData(row, Activities_col.CanPlayerJoin)) == 1 then return true end
  end
end

local function needs(category, id)
  local job = MAIL[id] and "Postman" or JOBS[category]
  if job then
    local text = "You need the " .. job .. " job"
    if LEVELS[id] then text = text .. " at level " .. LEVELS[id] end
    if RECIPES[category] then text = text .. " and the recipe" end
    return text .. " to play this."
  end
  if id == GARAGE then return "You need the Kart Driver or Demo Derby Driver job to play this." end
  if category == BATTLES then
    -- The server closes a battle only for the job or for the level.
    if anyOpen(category) then
      return "You need a higher level in this job to play this battle."
    end
    return "You need a combat job to play this, for example Brawler."
  end
  return "This game is not open yet."
end

local populate = MinigameDetail.Populate
function MinigameDetail.Populate(self, category, ...)
  local find = self.GetSwf
  local movie = find()
  if not movie then return populate(self, category, ...) end
  local reader = {}
  function reader.Invoke(_, name, ...)
    local values, count = { ... }, select("#", ...)
    -- index, count, id, picture, name, description, 1, members, 0, two art files, CanPlayerJoin, ...
    if name == "addHorzItem_lua" and values[12] == 0 then
      local ok, text = pcall(needs, tonumber(category), tonumber(values[3]))
      if ok then values[6] = text .. "\n\n" .. tostring(values[6] or "") end
    elseif name == "setDisableText_lua" and values[1] == Ui.GetString("NoPlayMessage") then
      values[1] = "You can't play this yet. The text above says what you need."
    end
    return movie:Invoke(name, unpack(values, 1, count))
  end
  self.GetSwf = function() return reader end
  local ok, problem = pcall(populate, self, category, ...)
  self.GetSwf = find
  if not ok then error(problem, 0) end
end

-- The client places the prompt only when it comes up, so an open one stayed where the old size had it.
local promptResize = InteractionPrompt.OnResize
function InteractionPrompt.OnResize(self, ...)
  promptResize(self, ...)
  if self.isUp then self:Display() end
end

-- "Ask for Help" and the videos opened a web page inside the game. Those pages are gone, and the client crashed.
-- Every way to the web page ends here: help on the screen's corner, in the menus and in minigames, and the old payment pages.
function WebBrowserHandler.Show(self)
  self.isMarket, self.isAddFundsChina, self.launchExternal, self.isNavigateUri, self.uri = false, false, false, false, nil
  tell("Ask for Help", 'Press "Get started" in the Free Realms Revival launcher.')
end

-- The "?" of the top bar put the bars and the map away for the web page.
local utilEvent = FRUtilNavigation.OnUserEvent
function FRUtilNavigation.OnUserEvent(self, event, ...)
  if event == "helpButtonClicked" then return WebBrowserHandler:Show() end
  return utilEvent(self, event, ...)
end

-- The minigames' "How to Play" page asks for this one, which the client never had.
function Options.askForHelp() WebBrowserHandler:Show() end

function VideoWindow.Show()
  tell("Video", "This video is no longer online.")
end

-- The calendar draws a chest on every day, but nothing ever comes out of it. The wheel is a real gift.
-- The Games window may be below, so it is put away too; that leaves the bars up, whatever the server says.
local function dailyWheel(window)
  window:Hide()
  QuestHandler:DismissAll()
  back = 2
  if (tonumber((Ui.GetRepeatingActivityCount("wheel"))) or 0) > 0 then return MiniGameFlashC.StartWheel() end
  tell("Daily Wheel", Ui.GetString("NoSpinMessage"))
end

for window, button in pairs({ [WelcomeHandler] = "ShowActivityCalander", [ActivityCalendar] = "OpenMysteryChest" }) do
  local windowEvent = window.OnUserEvent
  window.OnUserEvent = function(self, event, ...)
    if event == button then return dailyWheel(self) end
    return windowEvent(self, event, ...)
  end
end

-- The window for picking a pet, house or mount can keep the bars away when it closes, for the shop to open.
-- The last house tile asks for that after closing, so the next window to close left the bars away for good.
local openPicker = BrowserV2.ShowWindow
function BrowserV2.ShowWindow(self, ...)
  self.SuppressRestore = false
  return openPicker(self, ...)
end

-- A picked pet brings its own window with it. When the server refuses the pet, nothing brought the bars back.
local pick = BrowserV2.OnUserEvent
function BrowserV2.OnUserEvent(self, event, ...)
  if event == "SelectPet" then back = 60 end -- about a second (R), so the bars do not flash up before the pet comes
  return pick(self, event, ...)
end

-- No version number and nothing about a single release: this text stays in every later version.
-- LINE stands small in the welcome window, which shrinks anything longer than about 13 letters.
local LINE, NOTES, BODY = "Welcome!", "Free Realms Revival", "Welcome! Your pets are in Main Menu > Pets. "
  .. "What is new is on the download page and in the launcher."

local welcome = WelcomeHandler.Show
function WelcomeHandler.Show(self, ...)
  welcome(self, ...)
  if self.isVisible then
    pcall(function()
      self:GetSwf():Invoke("showReleaseNotes", Ui.GetReleaseNotesBeenRead() and 1 or 0, LINE, BODY,
        (Ui.GetStringById(894)))
    end)
  end
end

function UpdateNotes.ShowReleaseNotes(self)
  self:GetSwf():Invoke("setUpdateNotes", NOTES, BODY, (Ui.GetStringById(894)))
end

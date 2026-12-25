-- Draws a pet: both of its pictures on top of each other. The style sheets
-- switch between them and move them, by what the agent is doing.
local kit = tern.kit

local SIZE = 16

-- The colours a pet can use, by the letter that stands for each.
local COLOURS = {
	{ "0", "Ink", "#2b2a33" },
	{ "3", "Slate", "#6b6878" },
	{ "2", "Grey", "#a9a7b3" },
	{ "1", "White", "#f7f4ec" },
	{ "4", "Red", "#d9483b" },
	{ "5", "Orange", "#ee8a3c" },
	{ "6", "Yellow", "#f4c95d" },
	{ "e", "Cream", "#f6d9b4" },
	{ "f", "Brown", "#8a5a3c" },
	{ "7", "Green", "#6fb36a" },
	{ "8", "Pine", "#3f7d56" },
	{ "9", "Teal", "#5bb8b4" },
	{ "a", "Blue", "#4f7fd1" },
	{ "b", "Navy", "#33457a" },
	{ "c", "Purple", "#9a78cf" },
	{ "d", "Pink", "#f2a0b5" },
}
local HEX = {}
for _, colour in COLOURS do
	HEX[colour[1]] = colour[3]
end

-- A picture's canvas items at `px` a pixel, each run of one colour one box.
local function picture(pixels, px)
	local items = {}
	for y = 0, SIZE - 1 do
		local x = 0
		while x < SIZE do
			local at = y * SIZE + x + 1
			local letter = string.sub(pixels, at, at)
			local run = 1
			while x + run < SIZE and string.sub(pixels, at + run, at + run) == letter do
				run += 1
			end
			if HEX[letter] then
				table.insert(items, { "rect", x * px, y * px, run * px, px, fill = HEX[letter] })
			end
			x += run
		end
	end
	return items
end

-- `px`: 2, 3 or 4, the sizes in pet.css. `mood`: resting, working, needs, finished or ended.
local function pet(parent, key, it, px, mood)
	local box = kit.el(parent, key, "span", { class = "pet", ["data-mood"] = mood, ["data-px"] = tostring(px), ["aria-hidden"] = "true" })
	local body = kit.el(box, "body", "span", { class = "body" })
	kit.el(body, "a", "span", { class = "pic one", canvas = picture(it.a, px) })
	kit.el(body, "b", "span", { class = "pic two", canvas = picture(it.b, px) })
	if mood == "needs" then
		kit.el(box, "sign", "span", { class = "sign", text = "!" })
	elseif mood == "finished" then
		kit.el(box, "dot", "span", { class = "dot" })
	end
	return box
end

return { size = SIZE, colours = COLOURS, hex = HEX, picture = picture, pet = pet }

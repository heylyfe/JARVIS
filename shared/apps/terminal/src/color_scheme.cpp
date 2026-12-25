#include "terminal/color_scheme.h"

#include "terminal/model.h"

#include <sstream>

namespace terminal {
namespace {

std::vector<ColorScheme> make_schemes()
{
    return {
        { "dark",
            "LyfeOS Dark",
            {
                { "background", "#17171B" }, { "foreground", "#F5F5F2" }, { "cursor", "#A6C9F5" },
                { "selectionBackground", "#3A3A44" }, { "black", "#2E2E36" }, { "red", "#F28B95" },
                { "green", "#8FD4A4" }, { "yellow", "#F2CC6B" }, { "blue", "#A6C9F5" }, { "purple", "#C4B5ED" },
                { "cyan", "#8FD3D9" }, { "white", "#D5D8E0" }, { "brightBlack", "#949BAB" },
                { "brightRed", "#FFA8B2" }, { "brightGreen", "#AEE6BF" }, { "brightYellow", "#F7DC94" },
                { "brightBlue", "#C6DCF8" }, { "brightPurple", "#DCD0F2" }, { "brightCyan", "#ADE4E8" },
                { "brightWhite", "#F5F5F2" },
            } },
        { "light",
            "LyfeOS Light",
            {
                { "background", "#F5F5F2" }, { "foreground", "#17171B" }, { "cursor", "#1845F5" },
                { "selectionBackground", "#C2CDF2" }, { "black", "#17171B" }, { "red", "#C0283F" },
                { "green", "#1E7A46" }, { "yellow", "#7A5200" }, { "blue", "#1845F5" }, { "purple", "#6B3FB8" },
                { "cyan", "#0B6E78" }, { "white", "#D8D8D2" }, { "brightBlack", "#565D6D" },
                { "brightRed", "#A11E34" }, { "brightGreen", "#17633A" }, { "brightYellow", "#614100" },
                { "brightBlue", "#1236C4" }, { "brightPurple", "#55309A" }, { "brightCyan", "#085760" },
                { "brightWhite", "#FFFFFF" },
            } },
    };
}

const char* const ansi_order[] = { "black", "red", "green", "yellow", "blue", "purple", "cyan", "white" };

std::string toml_list(const ColorScheme& scheme, const std::string& prefix)
{
    std::string out = "[";
    for (std::size_t index = 0; index < 8; ++index) {
        std::string slot = ansi_order[index];
        if (!prefix.empty()) {
            slot[0] = static_cast<char>(slot[0] - 'a' + 'A');
            slot = prefix + slot;
        }
        out += (index ? ", \"" : "\"") + scheme.color(slot) + "\"";
    }
    return out + "]";
}

}

const std::string& ColorScheme::color(const std::string& slot) const
{
    for (const auto& entry : slots) {
        if (entry.first == slot) {
            return entry.second;
        }
    }
    fail("unknown_color_slot", "unknown colour slot: " + slot);
}

const std::vector<ColorScheme>& color_schemes()
{
    static const auto schemes = make_schemes();
    return schemes;
}

const ColorScheme& color_scheme(const std::string& theme)
{
    for (const auto& scheme : color_schemes()) {
        if (scheme.theme == theme) {
            return scheme;
        }
    }
    fail("unknown_theme", "unknown theme (expected dark or light): " + theme);
}

std::string windows_terminal_fragment()
{
    std::ostringstream out;
    out << "{\n  \"schemes\": [\n";
    bool first_scheme = true;
    for (const auto& scheme : color_schemes()) {
        out << (first_scheme ? "" : ",\n") << "    {\n      \"name\": \"" << scheme.name << "\"";
        first_scheme = false;
        for (const auto& [slot, hex] : scheme.slots) {
            const auto key = slot == "cursor" ? std::string("cursorColor") : slot;
            out << ",\n      \"" << key << "\": \"" << hex << "\"";
        }
        out << "\n    }";
    }
    out << "\n  ]\n}\n";
    return out.str();
}

std::string wezterm_scheme(const std::string& theme)
{
    const auto& scheme = color_scheme(theme);
    std::ostringstream out;
    out << "# " << scheme.name << " for WezTerm: save as <config dir>/colors/" << scheme.name << ".toml\n"
        << "# and set config.color_scheme = '" << scheme.name << "'. Generated from LyfeOS design tokens.\n"
        << "[colors]\n"
        << "foreground = \"" << scheme.color("foreground") << "\"\n"
        << "background = \"" << scheme.color("background") << "\"\n"
        << "cursor_bg = \"" << scheme.color("cursor") << "\"\n"
        << "cursor_border = \"" << scheme.color("cursor") << "\"\n"
        << "cursor_fg = \"" << scheme.color("background") << "\"\n"
        << "selection_bg = \"" << scheme.color("selectionBackground") << "\"\n"
        << "selection_fg = \"" << scheme.color("foreground") << "\"\n"
        << "ansi = " << toml_list(scheme, "") << "\n"
        << "brights = " << toml_list(scheme, "bright") << "\n\n"
        << "[metadata]\nname = \"" << scheme.name << "\"\n";
    return out.str();
}

std::string alacritty_scheme(const std::string& theme)
{
    const auto& scheme = color_scheme(theme);
    std::ostringstream out;
    out << "# " << scheme.name << " for Alacritty: add this file to [general] import.\n"
        << "# Generated from LyfeOS design tokens.\n"
        << "[colors.primary]\nbackground = \"" << scheme.color("background") << "\"\nforeground = \""
        << scheme.color("foreground") << "\"\n\n"
        << "[colors.cursor]\ntext = \"" << scheme.color("background") << "\"\ncursor = \"" << scheme.color("cursor")
        << "\"\n\n"
        << "[colors.selection]\ntext = \"" << scheme.color("foreground") << "\"\nbackground = \""
        << scheme.color("selectionBackground") << "\"\n";
    for (const char* group : { "normal", "bright" }) {
        out << "\n[colors." << group << "]\n";
        for (const char* base : ansi_order) {
            std::string slot = base;
            if (std::string(group) == "bright") {
                slot[0] = static_cast<char>(slot[0] - 'a' + 'A');
                slot = "bright" + slot;
            }
            const std::string key = std::string(base) == "purple" ? "magenta" : base;
            out << key << " = \"" << scheme.color(slot) << "\"\n";
        }
    }
    return out.str();
}

}

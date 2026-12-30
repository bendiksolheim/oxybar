-- Colours are 0xAARRGGBB. Plugins and init.lua both read from here.
return {
  colors = {
    bar = 0xcc1e1e2e,
    surface = 0xff313244,
    surface_dim = 0x66313244,
    hover = 0xff45475a,
    accent = 0xff89b4fa,
    text = 0xffcdd6f4,
    muted = 0xff7f849c,
    dark_text = 0xff1e1e2e,
    warning = 0xfffab387,
    danger = 0xfff38ba8,
  },
  -- Inside each widget, so they line up. Padding isn't inherited, so views set it themselves.
  padding = 6,
  fonts = {
    icon = "SF Pro:Bold:14",
    label = "SF Pro:Semibold:13",
    bold = "SF Pro:Bold:13",
  },
}

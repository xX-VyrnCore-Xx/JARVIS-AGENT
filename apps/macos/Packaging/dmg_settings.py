# dmgbuild settings: a fixed Finder window with JARVIS.app on the left and the Applications alias on the right.
import os
app = os.environ["JARVIS_APP"]
format = "UDZO"
filesystem = "HFS+"
files = [app]
symlinks = {"Applications": "/Applications"}
background = os.environ["JARVIS_DMG_BG"]
icon = os.environ["JARVIS_ICNS"]
icon_size = 128
text_size = 13
window_rect = ((200, 160), (660, 400))
icon_locations = {"JARVIS.app": (170, 190), "Applications": (490, 190)}
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
default_view = "icon-view"
arrange_by = None
include_icon_view_settings = True
include_list_view_settings = False

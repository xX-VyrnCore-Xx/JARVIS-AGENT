# dmgbuild settings: a fixed Finder window with JARVIS.app on the left and the Applications alias on the right.
import os
app = os.environ["JARVIS_APP"]
format = "UDZO"
filesystem = "HFS+"
files = [app]
symlinks = {"Applications": "/Applications"}
background = os.environ["JARVIS_DMG_BG"]
icon = os.environ["JARVIS_ICNS"]
icon_size = 112
text_size = 13
# The title bar sits inside the window rect: 28 pt extra keep the whole 400 pt background visible.
window_rect = ((200, 160), (660, 428))
icon_locations = {"JARVIS.app": (165, 185), "Applications": (495, 185)}
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
default_view = "icon-view"
arrange_by = None
include_icon_view_settings = True
include_list_view_settings = False

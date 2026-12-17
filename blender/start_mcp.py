import importlib.util
import os
import sys
import bpy

# Start an installed Blender MCP add-on for this Blender process only.
base = bpy.utils.user_resource("SCRIPTS", path="addons")
path = os.environ.get("KEF_BLENDER_ADDON", os.path.join(base, "blender_mcp.py"))
spec = importlib.util.spec_from_file_location("blender_mcp", path)
if spec is None or spec.loader is None:
    raise RuntimeError(f"Could not load Blender MCP add-on at {path}")
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)
server = module.BlenderMCPServer(host="127.0.0.1", port=int(os.environ.get("KEF_BLENDER_PORT", "9876")))
server.start()
bpy.types.kefdomain_mcp_server = server

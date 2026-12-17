import importlib.util
import os
import sys
import bpy

# Start an installed Blender MCP add-on for this Blender process only.
base = bpy.utils.user_resource("SCRIPTS", path="addons")
path = os.environ.get("KEF_BLENDER_ADDON", os.path.join(base, "blender_mcp.py"))
module = sys.modules.get("blender_mcp")
if module is None:
    spec = importlib.util.spec_from_file_location("blender_mcp", path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Could not load Blender MCP add-on at {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
if not hasattr(bpy.types.Scene, "blendermcp_port"):
    module.register()

port = int(os.environ.get("KEF_BLENDER_PORT", "9876"))
server = getattr(bpy.types, "blendermcp_server", None)
if server is not None and server.running:
    if server.port != port:
        raise RuntimeError(f"Blender MCP is already running on port {server.port}")
else:
    server = module.BlenderMCPServer(host="127.0.0.1", port=port)
    bpy.types.blendermcp_server = server
    server.start()
    if not server.running:
        raise RuntimeError(f"Blender MCP could not start on port {port}")

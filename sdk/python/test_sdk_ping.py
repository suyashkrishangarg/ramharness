import threading
import time
import subprocess
import sys
import os

from ramharness_sdk import RamharnessClient, ErrorCodes

print("Testing Python SDK imports and types...")
client = RamharnessClient("http://127.0.0.1:9999", auth_token="secret")
print(f"Client initialized with id={client.client_id}")
print(f"ErrorCodes: UNAUTHORIZED={ErrorCodes.UNAUTHORIZED}, ALREADY_RESOLVED={ErrorCodes.ALREADY_RESOLVED}")
print("SDK structure verified.")


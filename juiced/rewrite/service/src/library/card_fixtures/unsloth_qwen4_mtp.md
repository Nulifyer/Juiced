
## Use with llama.cpp

Built-in MTP layer:

```bash
./llama-server -hf unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_XL --spec-type draft-mtp --spec-draft-n-max 2
```

Separate MTP file:

```bash
hf download unsloth/Qwen4-35B-A3B-GGUF MTP/mtp-Qwen4-35B-A3B-Q8_0.gguf --local-dir .
./llama-server -hf unsloth/Qwen4-35B-A3B-GGUF:UD-Q4_K_XL \
    -md MTP/mtp-Qwen4-35B-A3B-Q8_0.gguf --spec-type draft-mtp --spec-draft-n-max 2
```

## Update the MTP layer in files you already downloaded

`graft_mtp.py` downloads only the MTP bytes of each file and patches it in place. It writes nothing unless your file is
byte-for-byte the previous release and the result is byte-for-byte the current one (sha256 checked).

```bash
pip install huggingface_hub
hf download unsloth/Qwen4-35B-A3B-GGUF MTP/graft_mtp.py --local-dir .
python MTP/graft_mtp.py path/to/Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf
```

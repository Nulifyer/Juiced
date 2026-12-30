"""Checks an SGLang-style engine's arithmetic against a plain PyTorch run of the same checkpoint.

Only for Qwen3 MoE GPTQ Int4 checkpoints with group size 128. Run it with the engine environment's Python.

    record  MODEL_DIR ENGINE_URL OUT.json   greedy answers from the running engine
    compare MODEL_DIR OUT.json              stop the engine first; needs about 8 GB of GPU memory

A sound engine picks the same token about 97% of the time or more, and every miss is a near tie.
"""
import json, sys, urllib.request
from transformers import AutoTokenizer

mode, directory = sys.argv[1:3]
tokenizer = AutoTokenizer.from_pretrained(directory)


def prompts():
    for want in ("f(g(h(1)), [2, (3)])", "[[[1, 2]], [3, [4, 5]]]", "{'a': [1, {'b': [2]}]}"):
        yield "Repeat this exactly, with nothing else: " + want
    for count in (30, 130, 200, 340):
        lines = [f"Line {i}: the {['red', 'blue', 'green'][i % 3]} box holds {(i + count) * 7 % 97} pins." for i in range(count)]
        yield " ".join(lines) + "\nList the number of pins in the first ten green boxes, then describe the pattern."


def record(url, out):
    rows = []
    for prompt in prompts():
        ids = tokenizer.encode(f"<|im_start|>user\n{prompt}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")
        body = {"input_ids": ids, "sampling_params": {"temperature": 0, "max_new_tokens": 120}, "return_logprob": True}
        request = urllib.request.Request(url + "/generate", json.dumps(body).encode(), {"content-type": "application/json"})
        info = json.load(urllib.request.urlopen(request, timeout=600))["meta_info"]["output_token_logprobs"]
        rows.append([ids, [item[1] for item in info], [item[0] for item in info]])
    json.dump(rows, open(out, "w"))


def compare(path):
    import torch
    from safetensors import safe_open

    F = torch.nn.functional
    config = json.load(open(directory + "/config.json"))
    file = safe_open(directory + "/model.safetensors", "pt")
    names, gpu, real = set(file.keys()), "cuda", torch.float32
    layers, heads, groups = config["num_hidden_layers"], config["num_attention_heads"], config["num_key_value_heads"]
    size, hidden = config["head_dim"], config["hidden_size"]
    theta = config.get("rope_theta") or config["rope_parameters"]["rope_theta"]

    def weight(name):
        if name + ".qweight" not in names:
            return file.get_tensor(name + ".weight").to(gpu, real)
        packed, scales = file.get_tensor(name + ".qweight").to(gpu), file.get_tensor(name + ".scales").to(gpu, real)
        whole = torch.stack([(packed >> (4 * i)) & 15 for i in range(8)], 1).reshape(-1, packed.shape[1])
        return ((whole.to(real) - 8) * scales.repeat_interleave(whole.shape[0] // scales.shape[0], 0)).T

    def norm(x, name):
        return x * torch.rsqrt(x.pow(2).mean(-1, keepdim=True) + config["rms_norm_eps"]) * weight(name)

    rows = json.load(open(path))
    sequences = [(ids + made, len(ids)) for ids, made, _ in rows]
    length, batch = max(len(ids) for ids, _ in sequences), len(rows)
    ids = torch.tensor([ids + [0] * (length - len(ids)) for ids, _ in sequences], device=gpu)
    angles = torch.arange(length, device=gpu, dtype=real)[:, None] / theta ** (torch.arange(0, size, 2, device=gpu, dtype=real) / size)
    angles = torch.cat([angles, angles], -1)
    turn = lambda y: y * angles.cos() + torch.cat([-y[..., size // 2 :], y[..., : size // 2]], -1) * angles.sin()
    with torch.no_grad():
        x = F.embedding(ids, weight("model.embed_tokens"))
        for layer in range(layers):
            block = f"model.layers.{layer}."
            attention, h = block + "self_attn.", norm(x, block + "input_layernorm")
            split = lambda name, count: (h @ weight(attention + name).T).view(batch, length, count, size)
            q = turn(norm(split("q_proj", heads), attention + "q_norm").transpose(1, 2))
            k = turn(norm(split("k_proj", groups), attention + "k_norm").transpose(1, 2)).repeat_interleave(heads // groups, 1)
            v = split("v_proj", groups).transpose(1, 2).repeat_interleave(heads // groups, 1)
            mixed = F.scaled_dot_product_attention(q, k, v, is_causal=True).transpose(1, 2).reshape(batch, length, -1)
            x = x + mixed @ weight(attention + "o_proj").T
            h = norm(x, block + "post_attention_layernorm").reshape(-1, hidden)
            share, chosen = (h @ weight(block + "mlp.gate").T).softmax(-1).topk(config["num_experts_per_tok"], -1)
            share, total = share / share.sum(-1, keepdim=True), torch.zeros_like(h)
            for expert in chosen.unique().tolist():
                row, column = (chosen == expert).nonzero(as_tuple=True)
                name, y = f"{block}mlp.experts.{expert}.", h[row]
                y = F.silu(y @ weight(name + "gate_proj").T) * (y @ weight(name + "up_proj").T)
                total.index_add_(0, row, (y @ weight(name + "down_proj").T) * share[row, column][:, None])
            x = x + total.view_as(x)
        x, head = norm(x, "model.norm"), weight("lm_head")
        for index, (sequence, start) in enumerate(sequences):
            scores = (x[index, start - 1 : len(sequence) - 1] @ head.T).log_softmax(-1)
            made = torch.tensor(sequence[start:], device=gpu)
            misses = (scores.argmax(-1) != made).nonzero()[:, 0].tolist()
            gaps = [round(float(scores[i].max() - scores[i, made[i]]), 2) for i in misses]
            print(f"{start} tokens in: same pick {len(made) - len(misses)}/{len(made)}, gaps at the misses {gaps}")


record(*sys.argv[3:]) if mode == "record" else compare(*sys.argv[3:])

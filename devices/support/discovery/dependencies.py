"""Describe declared controller dependencies, without granting hardware access."""
from .dtb import number

SPECIFIERS = {"clocks": "#clock-cells", "resets": "#reset-cells",
              "power-domains": "#power-domain-cells", "dmas": "#dma-cells",
              "iommus": "#iommu-cells", "*-gpios": "#gpio-cells",
              "interrupts-extended": "#interrupt-cells"}
PIN_VALUES = {"pins", "pinmux", "mediatek,pins", "drive-strength", "slew-rate"}
PIN_FLAGS = {"output-high", "output-low", "input-enable", "bias-pull-up",
             "bias-pull-down", "bias-disable", "drive-open-drain"}


class Index:
    def __init__(self, tree):
        self.tree, self.providers, self.duplicates = tree, {}, set()
        self.pin_cache = {}
        for path, props in tree.nodes.items():
            raw = props.get("phandle", props.get("linux,phandle"))
            if raw is None:
                continue
            if len(raw) != 4 or number(raw) in (0, 0xffffffff):
                continue
            value = number(raw)
            if value in self.providers:
                self.duplicates.add(value)
            self.providers[value] = path

    def provider(self, value):
        if value in self.duplicates or value not in self.providers:
            raise ValueError("Unknown or duplicate resource provider")
        return self.providers[value]

    def pins(self, provider):
        if provider in self.pin_cache:
            return self.pin_cache[provider]
        result = []
        for path, props in self.tree.nodes.items():
            if path != provider and not path.startswith(provider + "/"):
                continue
            settings = {}
            for key in PIN_VALUES & props.keys():
                data = props[key]
                if len(data) % 4 == 0 and len(data) <= 512:
                    settings[key] = [number(data[i:i + 4]) for i in range(0, len(data), 4)]
            for key in PIN_FLAGS & props.keys():
                if not props[key]:
                    settings[key] = True
            if settings:
                result.append({"node": path, "settings": settings})
            if len(result) == 64:
                break
        self.pin_cache[provider] = result
        return result

    def interrupts(self, path):
        """Keep raw specifiers; controller-specific IRQ numbering stays in BSPs."""
        raw = self.tree.nodes[path].get("interrupts")
        if raw is None:
            return None
        node = path
        while "interrupt-parent" not in self.tree.nodes[node] and node != "/":
            node = node.rsplit("/", 1)[0] or "/"
        parent = self.tree.nodes[node].get("interrupt-parent")
        result = {"runtime_verified": False, "provider": None, "specifiers": []}
        try:
            if not raw or len(raw) % 4 or len(raw) > 4096:
                raise ValueError("Invalid interrupt cell bounds")
            result["raw_cells"] = [number(raw[i:i + 4]) for i in range(0, len(raw), 4)]
            if parent is None or len(parent) != 4:
                raise ValueError("Interrupt parent unresolved; interrupt-map may require a bus adapter")
            provider = self.provider(number(parent))
            result["provider"] = provider
            width = self.tree.nodes[provider].get("#interrupt-cells")
            if width is None or len(width) != 4 or not 1 <= number(width) <= 16:
                raise ValueError("Missing/unsupported interrupt argument width")
            width = number(width)
            if len(result["raw_cells"]) % width:
                raise ValueError("Truncated interrupt specifier")
            result["specifiers"] = [result["raw_cells"][i:i + width]
                                    for i in range(0, len(result["raw_cells"]), width)]
        except ValueError as error:
            result["decoding_gap"] = str(error)
        return result

    def describe(self, path):
        props = self.tree.nodes[path]
        references, gaps = [], []
        for key, data in props.items():
            count_name = SPECIFIERS.get(key)
            if key.endswith("-gpios") or key == "gpios":
                count_name = SPECIFIERS["*-gpios"]
            pin = key.startswith("pinctrl-") and key[8:].isdigit()
            single = key.endswith("-supply") or key == "interrupt-parent"
            if not (count_name or pin or single):
                continue
            try:
                if not data or len(data) % 4 or len(data) > 4096:
                    raise ValueError("Invalid dependency cell bounds")
                cells = [number(data[i:i + 4]) for i in range(0, len(data), 4)]
                cursor = 0
                while cursor < len(cells):
                    target = self.provider(cells[cursor])
                    cursor += 1
                    count = 0
                    if count_name:
                        raw = self.tree.nodes[target].get(count_name)
                        if raw is None or len(raw) != 4 or number(raw) > 16:
                            raise ValueError("Missing/unsupported provider argument width")
                        count = number(raw)
                    if cursor + count > len(cells) or (single and len(cells) != 1):
                        raise ValueError("Truncated dependency arguments")
                    item = {"property": key, "provider": target, "arguments": cells[cursor:cursor + count],
                            "runtime_verified": False}
                    cursor += count
                    if pin:
                        item["pin_settings"] = self.pins(target)
                    if len(references) >= 128:
                        raise ValueError("Controller dependency count exceeded")
                    references.append(item)
            except ValueError as error:
                gaps.append({"property": key, "reason": str(error)})
        # Standard zero-size buses (I2C/SPI) carry an address, not a RAM extent.
        parent = path.rsplit("/", 1)[0] or "/"
        bus = self.tree.nodes.get(parent, {})
        address = None
        if bus.get("#size-cells") == bytes(4) and props.get("reg"):
            ac = bus.get("#address-cells")
            if ac in ((1).to_bytes(4, "big"), (2).to_bytes(4, "big")):
                width = number(ac)
                if len(props["reg"]) == width * 4:
                    address = number(props["reg"])
        return {"references": references, "decoding_gaps": gaps, "declared_bus_address": address,
                "interrupts": self.interrupts(path)}

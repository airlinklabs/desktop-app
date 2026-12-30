package dev.airlink.client.mixin;

import dev.airlink.client.screen.AirlinkServersScreen;
import net.minecraft.client.gui.components.Button;
import net.minecraft.client.gui.screens.Screen;
import net.minecraft.client.gui.screens.TitleScreen;
import net.minecraft.network.chat.Component;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(TitleScreen.class)
public abstract class TitleScreenMixin extends Screen {
	private TitleScreenMixin(Component title) {
		super(title);
	}

	@Inject(method = "init", at = @At("TAIL"))
	private void airlink$addButton(CallbackInfo ci) {
		if (this.minecraft == null) return;
		this.addRenderableWidget(Button.builder(Component.literal("Airlink"), b -> this.minecraft.setScreen(new AirlinkServersScreen(this)))
			.bounds(6, 6, 76, 20)
			.build());
	}
}

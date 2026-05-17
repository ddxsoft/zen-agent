#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
猜数字小游戏
作者: zen-agent
规则: 系统随机生成 1-100 之间的数字，玩家猜测直到猜中
"""

import random

def main():
    print("=" * 50)
    print("      🎮  欢迎来到猜数字游戏  🎮")
    print("=" * 50)
    print("\n规则说明：")
    print("  • 系统已生成一个 1 到 100 之间的随机整数")
    print("  • 输入你的猜测，系统会提示「太大」或「太小」")
    print("  • 猜对数字即获胜！\n")

    # 生成随机数
    secret_number = random.randint(1, 100)
    attempts = 0

    while True:
        try:
            # 获取用户输入
            guess = input(f"第 {attempts + 1} 次猜测，请输入数字 (1-100): ").strip()

            # 处理退出命令
            if guess.lower() in ['quit', 'exit', 'q', '退出']:
                print(f"\n游戏结束！正确答案是: {secret_number}")
                break

            # 转换为整数
            guess_num = int(guess)
            attempts += 1

            # 验证范围
            if guess_num < 1 or guess_num > 100:
                print("⚠️  请输入 1-100 之间的数字！")
                continue

            # 判断结果
            if guess_num < secret_number:
                print("📉  太小了！再大一点\n")
            elif guess_num > secret_number:
                print("📈  太大了！再小一点\n")
            else:
                print("\n" + "=" * 50)
                print(f"  🎉 恭喜你猜对了！答案就是 {secret_number}")
                print(f"  🏆 你总共猜了 {attempts} 次")
                print("=" * 50)

                # 评级系统
                if attempts <= 5:
                    print("  ⭐⭐⭐ 太厉害了！运气爆棚！")
                elif attempts <= 10:
                    print("  ⭐⭐ 不错哦，继续保持！")
                else:
                    print("  ⭐ 再接再厉，下次会更好！")
                print("=" * 50 + "\n")
                break

        except ValueError:
            print("❌  请输入有效的数字！\n")
        except KeyboardInterrupt:
            print(f"\n\n游戏中断！正确答案是: {secret_number}")
            break

    print("\n感谢游玩！再见 👋\n")

if __name__ == "__main__":
    main()
